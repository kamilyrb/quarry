//! Turns any PostgreSQL value (binary wire format) into a JSON cell for the result grid.
//!
//! Numbers that JavaScript cannot represent exactly (`int8`, `numeric`, `money`) become strings.
//! Types without a decoder show as `<typename>` rather than failing the whole query.

use std::error::Error;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime};
use fallible_iterator::FallibleIterator;
use postgres_protocol::types as wire;
use serde_json::{Value, json};
use tokio_postgres::types::{FromSql, Kind, Type};

type DecodeResult = Result<Value, Box<dyn Error + Sync + Send>>;

/// A single result cell. Accepts every column type.
pub struct Cell(pub Value);

impl<'a> FromSql<'a> for Cell {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        decode(ty, raw).map(Cell)
    }

    fn from_sql_null(_: &Type) -> Result<Self, Box<dyn Error + Sync + Send>> {
        Ok(Cell(Value::Null))
    }

    fn accepts(_: &Type) -> bool {
        true
    }
}

const BYTEA_PREVIEW: usize = 256;

fn decode(ty: &Type, raw: &[u8]) -> DecodeResult {
    match ty.kind() {
        Kind::Domain(inner) => return decode(inner, raw),
        Kind::Enum(_) => return text(raw),
        Kind::Array(elem) => return array(elem, raw),
        _ => {}
    }
    Ok(match *ty {
        Type::BOOL => json!(wire::bool_from_sql(raw)?),
        Type::INT2 => json!(i16::from_be_bytes(raw.try_into()?)),
        Type::INT4 => json!(i32::from_be_bytes(raw.try_into()?)),
        Type::OID | Type::XID | Type::CID | Type::REGCLASS | Type::REGPROC | Type::REGTYPE => {
            json!(wire::oid_from_sql(raw)?)
        }
        Type::INT8 => json!(i64::from_be_bytes(raw.try_into()?).to_string()),
        Type::FLOAT4 => float(f32::from_be_bytes(raw.try_into()?) as f64),
        Type::FLOAT8 => float(f64::from_be_bytes(raw.try_into()?)),
        Type::NUMERIC => json!(numeric(raw)?),
        Type::MONEY => json!(money(i64::from_be_bytes(raw.try_into()?))),
        Type::CHAR => json!((wire::char_from_sql(raw)? as u8 as char).to_string()),
        Type::TEXT
        | Type::VARCHAR
        | Type::BPCHAR
        | Type::NAME
        | Type::UNKNOWN
        | Type::JSON
        | Type::XML => {
            return text(raw);
        }
        // jsonb binary format is a version byte followed by the JSON text.
        Type::JSONB => match raw.split_first() {
            Some((1, rest)) => return text(rest),
            _ => return Err("unsupported jsonb version".into()),
        },
        Type::UUID => json!(uuid::Uuid::from_bytes(wire::uuid_from_sql(raw)?).to_string()),
        Type::BYTEA => json!(bytea(wire::bytea_from_sql(raw))),
        Type::DATE => json!(date(wire::date_from_sql(raw)?)),
        Type::TIME => json!(time(wire::time_from_sql(raw)?)),
        Type::TIMESTAMP => json!(timestamp(wire::timestamp_from_sql(raw)?, "")),
        Type::TIMESTAMPTZ => json!(timestamp(wire::timestamp_from_sql(raw)?, "+00")),
        Type::INTERVAL => json!(interval(raw)?),
        Type::INET | Type::CIDR => {
            let inet = wire::inet_from_sql(raw)?;
            json!(format!("{}/{}", inet.addr(), inet.netmask()))
        }
        // Extension types whose binary form is plain text.
        _ if matches!(ty.name(), "citext" | "ltree" | "lquery" | "ltxtquery") => return text(raw),
        _ => json!(format!("<{}>", ty.name())),
    })
}

fn text(raw: &[u8]) -> DecodeResult {
    Ok(json!(wire::text_from_sql(raw)?))
}

fn float(f: f64) -> Value {
    if f.is_finite() {
        json!(f)
    } else if f.is_nan() {
        json!("NaN")
    } else if f > 0.0 {
        json!("Infinity")
    } else {
        json!("-Infinity")
    }
}

/// Multi-dimensional arrays are returned flattened.
fn array(elem: &Type, raw: &[u8]) -> DecodeResult {
    let arr = wire::array_from_sql(raw)?;
    let mut out = Vec::new();
    let mut values = arr.values();
    while let Some(v) = values.next()? {
        out.push(match v {
            Some(bytes) => decode(elem, bytes)?,
            None => Value::Null,
        });
    }
    Ok(Value::Array(out))
}

fn bytea(bytes: &[u8]) -> String {
    let mut s = String::from("\\x");
    for b in bytes.iter().take(BYTEA_PREVIEW) {
        s.push_str(&format!("{b:02x}"));
    }
    if bytes.len() > BYTEA_PREVIEW {
        s.push_str(&format!("… ({} bytes)", bytes.len()));
    }
    s
}

fn money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn epoch() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2000, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
}

fn date(days: i32) -> String {
    match days {
        i32::MAX => "infinity".into(),
        i32::MIN => "-infinity".into(),
        d => epoch()
            .date()
            .checked_add_signed(Duration::days(d.into()))
            .map_or_else(|| format!("<date {d}>"), |x| x.to_string()),
    }
}

fn time(micros: i64) -> String {
    let t = NaiveTime::MIN + Duration::microseconds(micros);
    t.format("%H:%M:%S%.f").to_string()
}

fn timestamp(micros: i64, suffix: &str) -> String {
    match micros {
        i64::MAX => "infinity".into(),
        i64::MIN => "-infinity".into(),
        m => epoch()
            .checked_add_signed(Duration::microseconds(m))
            .map_or_else(
                || format!("<timestamp {m}>"),
                |t| format!("{}{suffix}", t.format("%Y-%m-%d %H:%M:%S%.f")),
            ),
    }
}

fn interval(raw: &[u8]) -> Result<String, Box<dyn Error + Sync + Send>> {
    if raw.len() != 16 {
        return Err("invalid interval length".into());
    }
    let micros = i64::from_be_bytes(raw[0..8].try_into()?);
    let days = i32::from_be_bytes(raw[8..12].try_into()?);
    let months = i32::from_be_bytes(raw[12..16].try_into()?);
    let mut parts = Vec::new();
    let (years, months) = (months / 12, months % 12);
    for (n, unit) in [(years, "year"), (months, "mon"), (days, "day")] {
        if n != 0 {
            parts.push(format!("{n} {unit}{}", if n.abs() == 1 { "" } else { "s" }));
        }
    }
    if micros != 0 || parts.is_empty() {
        let sign = if micros < 0 { "-" } else { "" };
        let m = micros.unsigned_abs();
        let (secs, frac) = (m / 1_000_000, m % 1_000_000);
        let mut s = format!(
            "{sign}{:02}:{:02}:{:02}",
            secs / 3600,
            secs / 60 % 60,
            secs % 60
        );
        if frac != 0 {
            s.push_str(format!(".{frac:06}").trim_end_matches('0'));
        }
        parts.push(s);
    }
    Ok(parts.join(" "))
}

/// Binary numeric: ndigits, weight, sign, dscale (all 16-bit), then base-10000 digits.
fn numeric(raw: &[u8]) -> Result<String, Box<dyn Error + Sync + Send>> {
    let word = |i: usize| -> Result<u16, Box<dyn Error + Sync + Send>> {
        let b = raw.get(i * 2..i * 2 + 2).ok_or("truncated numeric")?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    };
    let ndigits = word(0)? as usize;
    let weight = word(1)? as i16 as i32;
    let sign = word(2)?;
    let dscale = word(3)? as usize;
    match sign {
        0xC000 => return Ok("NaN".into()),
        0xD000 => return Ok("Infinity".into()),
        0xF000 => return Ok("-Infinity".into()),
        0x0000 | 0x4000 => {}
        _ => return Err("invalid numeric sign".into()),
    }
    let digits = (0..ndigits)
        .map(|i| word(4 + i))
        .collect::<Result<Vec<_>, _>>()?;
    let digit = |i: i32| -> u16 {
        usize::try_from(i)
            .ok()
            .and_then(|i| digits.get(i))
            .copied()
            .unwrap_or(0)
    };

    let mut out = String::new();
    if sign == 0x4000 {
        out.push('-');
    }
    if weight < 0 {
        out.push('0');
    } else {
        for i in 0..=weight {
            if i == 0 {
                out.push_str(&digit(i).to_string());
            } else {
                out.push_str(&format!("{:04}", digit(i)));
            }
        }
    }
    if dscale > 0 {
        let mut frac = String::new();
        let mut pos = 1;
        while frac.len() < dscale {
            frac.push_str(&format!("{:04}", digit(weight + pos)));
            pos += 1;
        }
        frac.truncate(dscale);
        out.push('.');
        out.push_str(&frac);
    }
    Ok(out)
}
