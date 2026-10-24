//! Literal masking for text that is written to disk (query history, ADR-0018; audit log, ADR-0016).

use pg_query::protobuf::Token;

/// `sql` with comments removed and every string and number literal replaced by `$n`, or `None`
/// when that cannot be done with certainty (unparseable input, unknown tokens).
///
/// Works on the scanner tokens of the original text, not on a deparsed tree: deparsing turns some
/// literals into identifiers (`ALTER ROLE r SET k = 'secret'`), and normalizing skips utility
/// statements. Identifiers are kept, so a quoted name that holds data stays visible.
pub fn mask(sql: &str) -> Option<String> {
    pg_query::parse(sql).ok()?;
    let scan = pg_query::scan(sql).ok()?;
    let mut out = String::with_capacity(sql.len());
    let mut pos = 0;
    let mut n = 0;
    for t in &scan.tokens {
        let (start, end) = (usize::try_from(t.start).ok()?, usize::try_from(t.end).ok()?);
        let replacement = match Token::try_from(t.token).ok()? {
            Token::Sconst
            | Token::Usconst
            | Token::Bconst
            | Token::Xconst
            | Token::Iconst
            | Token::Fconst => {
                n += 1;
                format!("${n}")
            }
            Token::SqlComment | Token::CComment => " ".into(),
            _ => continue,
        };
        out.push_str(sql.get(pos..start)?);
        out.push_str(&replacement);
        pos = end;
    }
    out.push_str(sql.get(pos..)?);
    // Removed comments leave blank lines and trailing spaces behind.
    Some(
        out.lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::mask;

    fn masked(sql: &str) -> String {
        mask(sql).unwrap_or_else(|| panic!("withheld: {sql}"))
    }

    #[test]
    fn literals_and_comments_are_removed() {
        let m =
            masked("SELECT * FROM users WHERE email = 'a@b.com' AND id = 42 -- ticket for Jane");
        assert_eq!(m, "SELECT * FROM users WHERE email = $1 AND id = $2");
        let m = masked(
            "/* Jane */ UPDATE t SET note = E'x\\ny', b = '\\xdead'::bytea WHERE k = B'101' OR h = X'ff'",
        );
        for leak in ["Jane", "dead", "101", "ff'"] {
            assert!(!m.contains(leak), "{m}");
        }
        let m = masked(
            "SELECT now() - interval '3 days', $$secret$$, $q$x$q$, U&'d\\0061t' UESCAPE '\\', 1.5e3",
        );
        for leak in ["3 days", "secret", "x$q", "0061", "1.5e3"] {
            assert!(!m.contains(leak), "{m}");
        }
    }

    /// Shapes where a deparse + normalize approach kept the value (db-safety-reviewer).
    #[test]
    fn utility_statements_are_masked_too() {
        for sql in [
            "ALTER ROLE app SET app.api_key = 'sk_live_jane'",
            "ALTER ROLE app IN DATABASE d SET app.api_key = 'sk_live_jane'",
            "ALTER FUNCTION f() SET app.api_key = 'sk_live_jane'",
            "ALTER SYSTEM SET app.k = 'sk_live_jane', 'b'",
            "ALTER ROLE app SET app.k = E'sk_live_jane\\x41'",
            "CREATE TABLE export AS SELECT * FROM cards WHERE pan = 4111111111111111",
            "CREATE VIEW v AS SELECT * FROM users WHERE phone = 4111111111111111",
            "CREATE TABLE t2 AS EXECUTE p(4111111111111111)",
            "CREATE POLICY p ON t USING (tenant_id = 4111111111111111)",
            "CREATE INDEX i ON t (a) WHERE tenant_id = 4111111111111111",
            "CREATE TABLE t (a bigint DEFAULT 4111111111111111)",
            "ALTER SEQUENCE s RESTART WITH 4111111111111111",
            "CREATE TABLE p PARTITION OF parent FOR VALUES FROM (4111111111111111) TO (4111111111111112)",
            "DO $$ BEGIN UPDATE users SET email = 'sk_live_jane'; END $$",
            "CREATE FUNCTION f() RETURNS text LANGUAGE sql AS $$ SELECT 'sk_live_jane' $$",
            "COMMENT ON TABLE users IS 'sk_live_jane'",
            "COPY t FROM '/home/sk_live_jane.csv'",
            "ALTER ROLE app PASSWORD 'sk_live_jane'",
        ] {
            let m = masked(sql);
            assert!(!m.contains("jane") && !m.contains("4111"), "{sql} -> {m}");
        }
    }

    #[test]
    fn unparseable_sql_is_withheld() {
        assert_eq!(mask("SELEC 'jane@x.com'"), None);
        assert_eq!(mask("SELECT 'unterminated"), None);
    }
}
