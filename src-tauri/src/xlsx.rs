//! XLSX export (ADR-0030). Cells keep their type where Excel can hold it exactly: booleans,
//! numbers, and int8 / numeric / money values with at most 15 significant digits. Everything else
//! is a text cell, so a value that starts with `=` is never a formula. Values Excel cannot hold
//! (too many rows or columns, text over 32,767 characters) fail the export instead of being cut.

use std::io::{Seek, Write};

use rust_xlsxwriter::{Format, Workbook, XlsxError};
use serde::Deserialize;
use serde_json::Value;

use crate::error::{AppError, AppResult};

/// Excel's row limit, the header row included.
const MAX_ROWS: u32 = 1_048_576;
const MAX_COLUMNS: usize = 16_384;

#[derive(Debug, Clone, Deserialize)]
pub struct XlsxColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    /// False when the values are the server's text for a type without an exact decoder; only
    /// used by the full export to choose what to cast (ADR-0030).
    #[serde(skip)]
    pub exact: bool,
}

pub struct XlsxWriter {
    workbook: Workbook,
    columns: Vec<XlsxColumn>,
    /// Next row to write (0 is the header).
    row: u32,
}

impl XlsxWriter {
    /// A single worksheet with a bold, frozen header row. Rows are spilled to an unnamed temporary
    /// file as they come (constant memory), so a full export does not hold the result in memory.
    pub fn new(columns: Vec<XlsxColumn>) -> AppResult<Self> {
        if columns.len() > MAX_COLUMNS {
            return Err(AppError::Invalid(format!(
                "Excel holds at most {MAX_COLUMNS} columns; export as CSV instead"
            )));
        }
        let mut workbook = Workbook::new();
        let bold = Format::new().set_bold();
        let sheet = workbook
            .add_worksheet_with_constant_memory()
            .map_err(xlsx)?;
        sheet.set_name("Result").map_err(xlsx)?;
        for (i, c) in columns.iter().enumerate() {
            sheet
                .write_string_with_format(0, i as u16, &c.name, &bold)
                .map_err(|e| cell_error(e, &c.name))?;
        }
        sheet.set_freeze_panes(1, 0).map_err(xlsx)?;
        Ok(XlsxWriter {
            workbook,
            columns,
            row: 1,
        })
    }

    pub fn push(&mut self, values: &[Value]) -> AppResult<()> {
        if values.len() != self.columns.len() {
            return Err(AppError::Invalid(format!(
                "a row has {} values for {} columns",
                values.len(),
                self.columns.len()
            )));
        }
        if self.row >= MAX_ROWS {
            return Err(AppError::Invalid(
                "Excel holds at most 1,048,575 rows; export as CSV instead".into(),
            ));
        }
        let sheet = self.workbook.worksheet_from_index(0).map_err(xlsx)?;
        for (i, (v, c)) in values.iter().zip(&self.columns).enumerate() {
            let col = i as u16;
            let written = match v {
                Value::Null => continue,
                Value::Bool(b) => sheet.write_boolean(self.row, col, *b).map(|_| ()),
                Value::Number(n) => match n.as_f64() {
                    Some(f) => sheet.write_number(self.row, col, f).map(|_| ()),
                    None => sheet.write_string(self.row, col, n.to_string()).map(|_| ()),
                },
                Value::String(s) => match exact_number(&c.type_name, s) {
                    Some(f) => sheet.write_number(self.row, col, f).map(|_| ()),
                    None => sheet.write_string(self.row, col, s).map(|_| ()),
                },
                Value::Array(_) | Value::Object(_) => {
                    sheet.write_string(self.row, col, v.to_string()).map(|_| ())
                }
            };
            written.map_err(|e| cell_error(e, &c.name))?;
        }
        self.row += 1;
        Ok(())
    }

    /// Data rows written so far.
    pub fn rows(&self) -> u64 {
        u64::from(self.row - 1)
    }

    pub fn finish<W: Write + Seek + Send>(mut self, out: W) -> AppResult<u64> {
        self.workbook.save_to_writer(out).map_err(xlsx)?;
        Ok(self.rows())
    }
}

/// An int8 / numeric / money value as a number when Excel's 15 significant digits hold it exactly.
fn exact_number(type_name: &str, s: &str) -> Option<f64> {
    if !matches!(type_name, "int8" | "numeric" | "money") {
        return None;
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        || digits.bytes().filter(|&b| b == b'.').count() > 1
    {
        return None;
    }
    let significant = digits.replace('.', "");
    let significant = significant.trim_start_matches('0');
    let significant = if digits.contains('.') {
        significant.trim_end_matches('0')
    } else {
        significant
    };
    if significant.len() > 15 {
        return None;
    }
    s.parse::<f64>().ok().filter(|f| f.is_finite())
}

fn xlsx(e: XlsxError) -> AppError {
    AppError::Invalid(format!("could not write the XLSX file: {e}"))
}

fn cell_error(e: XlsxError, column: &str) -> AppError {
    match e {
        XlsxError::MaxStringLengthExceeded => AppError::Invalid(format!(
            "a value in column \"{column}\" is longer than Excel allows (32,767 characters); export as CSV instead"
        )),
        other => xlsx(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn col(name: &str, type_name: &str) -> XlsxColumn {
        XlsxColumn {
            name: name.into(),
            type_name: type_name.into(),
            exact: true,
        }
    }

    #[test]
    fn big_numbers_become_numbers_only_when_exact() {
        assert_eq!(exact_number("int8", "42"), Some(42.0));
        assert_eq!(exact_number("numeric", "-12.50"), Some(-12.5));
        assert_eq!(exact_number("numeric", "0.000123"), Some(0.000123));
        assert_eq!(exact_number("money", "1234.56"), Some(1234.56));
        assert_eq!(
            exact_number("int8", "123456789012345"),
            Some(123456789012345.0)
        );
        assert_eq!(exact_number("int8", "9223372036854775807"), None);
        assert_eq!(exact_number("numeric", "0.1234567890123456"), None);
        assert_eq!(exact_number("numeric", "NaN"), None);
        assert_eq!(exact_number("numeric", "1e5"), None);
        assert_eq!(exact_number("text", "42"), None);
        assert_eq!(exact_number("numeric", "-"), None);
        assert_eq!(exact_number("numeric", "1.2.3"), None);
    }

    fn sheet_xml(bytes: Vec<u8>) -> String {
        // The worksheet part of the zip, inflated, to check what Excel will read.
        let dir = std::env::temp_dir().join(format!("socviewer-xlsx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.xlsx");
        std::fs::write(&file, bytes).unwrap();
        let out = std::process::Command::new("unzip")
            .args(["-p", file.to_str().unwrap(), "xl/worksheets/sheet1.xml"])
            .output()
            .unwrap();
        std::fs::remove_dir_all(dir).ok();
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn writes_typed_cells_and_never_a_formula() {
        let mut w = XlsxWriter::new(vec![
            col("id", "int8"),
            col("ok", "bool"),
            col("note", "text"),
            col("tags", "_text"),
            col("score", "float8"),
        ])
        .unwrap();
        w.push(&[
            json!("7"),
            json!(true),
            json!("=HYPERLINK(\"x\")"),
            json!(["a", null]),
            json!(1.5),
        ])
        .unwrap();
        w.push(&[
            Value::Null,
            Value::Null,
            json!("plain"),
            Value::Null,
            json!("NaN"),
        ])
        .unwrap();
        assert_eq!(w.rows(), 2);
        let mut buf = std::io::Cursor::new(Vec::new());
        assert_eq!(w.finish(&mut buf).unwrap(), 2);
        let xml = sheet_xml(buf.into_inner());
        assert!(!xml.contains("<f>"), "no formula cells: {xml}");
        assert!(xml.contains("<c r=\"A2\""), "{xml}");
        assert!(xml.contains("<v>7</v>"), "int8 as a number: {xml}");
        assert!(xml.contains("t=\"b\""), "boolean cell: {xml}");
        assert!(
            xml.contains("=HYPERLINK"),
            "formula text kept as text: {xml}"
        );
        assert!(
            xml.contains("[&quot;a&quot;,null]") || xml.contains("[\"a\",null]"),
            "{xml}"
        );
        assert!(!xml.contains("<c r=\"A3\""), "NULL is an empty cell: {xml}");
    }

    #[test]
    fn values_excel_cannot_hold_fail_instead_of_being_cut() {
        let mut w = XlsxWriter::new(vec![col("body", "text")]).unwrap();
        let err = w.push(&[json!("x".repeat(40_000))]).unwrap_err();
        assert!(err.to_string().contains("\"body\""), "{err}");

        let mut w = XlsxWriter::new(vec![col("n", "int4")]).unwrap();
        w.row = MAX_ROWS;
        assert!(
            w.push(&[json!(1)])
                .unwrap_err()
                .to_string()
                .contains("1,048,575")
        );

        let many = (0..=MAX_COLUMNS)
            .map(|i| col(&i.to_string(), "int4"))
            .collect();
        assert!(XlsxWriter::new(many).is_err());
    }
}
