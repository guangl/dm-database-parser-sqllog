mod builder;
mod framing;
mod indicators;
mod metadata;

use super::{FileEncodingHint, decode};
use crate::{ParseError, Sqllog};

fn parse_record(bytes: &[u8]) -> Result<Sqllog, ParseError> {
    decode::parse(&mut bytes.to_vec(), FileEncodingHint::Auto, 0)
}

fn record_bytes(body: &str, tail: &str) -> Vec<u8> {
    let header = "2025-11-17 16:09:41.123 (EP[1] sess:123 thrd:456 user:alice trxid:789 stmt:0x1 appname:bench) ";
    format!("{header}{body}{tail}").into_bytes()
}

#[test]
fn large_utf8_sql_takes_ownership_of_the_input_allocation() {
    let mut bytes = record_bytes(&"x".repeat(super::LARGE_RECORD_BYTES), "");
    let allocation = bytes.as_ptr();
    let log = decode::parse(&mut bytes, FileEncodingHint::Utf8, 1).unwrap();
    assert_eq!(log.sql.as_ptr(), allocation);
    assert_eq!(log.sql.len(), super::LARGE_RECORD_BYTES);
    assert_eq!(bytes.capacity(), 0);
}

#[test]
fn performance_metrics_ora_tag_strips_colon_space_prefix() {
    let raw = record_bytes(
        "[ORA] : SELECT 1 FROM DUAL ",
        "EXECTIME: 5.0(ms) ROWCOUNT: 1(rows) EXEC_ID: 42.",
    );
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.tag.as_deref(), Some("ORA"));
    assert_eq!(rec.sql, "SELECT 1 FROM DUAL ");
    assert!((rec.exectime - 5.0).abs() < 1e-6);
    assert_eq!(rec.rowcount, 1);
    assert_eq!(rec.exec_id, 42);
}

#[test]
fn performance_metrics_ora_tag_no_prefix_unchanged() {
    let raw = record_bytes(
        "[ORA] SELECT 1 FROM DUAL ",
        "EXECTIME: 5.0(ms) ROWCOUNT: 1(rows) EXEC_ID: 42.",
    );
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.tag.as_deref(), Some("ORA"));
    assert_eq!(rec.sql, "SELECT 1 FROM DUAL ");
}

#[test]
fn performance_metrics_non_ora_tag_keeps_prefix_intact() {
    let raw = record_bytes("[SEL] : SELECT 1 ", "EXEC_ID: 7.");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.tag.as_deref(), Some("SEL"));
    assert_eq!(rec.sql, ": SELECT 1 ");
}

#[test]
fn performance_metrics_no_tag_keeps_prefix_intact() {
    let raw = record_bytes(": SELECT 1 ", "EXEC_ID: 7.");
    let rec = parse_record(&raw).unwrap();
    assert!(rec.tag.is_none());
    assert_eq!(rec.sql, ": SELECT 1 ");
}

#[test]
fn performance_metrics_ora_tag_only_colon_space_sql_empty_after_strip() {
    let raw = record_bytes("[ORA] : ", "EXEC_ID: 1.");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.tag.as_deref(), Some("ORA"));
    assert_eq!(rec.sql, "");
}

#[test]
fn tag_extraction_and_body_trim() {
    let raw = b"2025-11-17 16:09:41.123 (EP[1] sess:123 thrd:456 user:u trxid:3 stmt:4 appname:bench) [SEL] SELECT 1; EXEC_ID: 42.";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.tag.as_deref(), Some("SEL"));
    assert_eq!(rec.sql, "SELECT 1; ");
}

#[test]
fn parse_record_single_line_no_newline() {
    let raw =
        b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:U trxid:3 stmt:4 appname:a) SELECT 1";
    let rec = parse_record(raw).unwrap();
    assert_eq!(rec.ts, "2025-11-17 16:09:41.123");
    assert!(rec.sql.contains("SELECT"));
}

/// Record >= 23 bytes with valid timestamp but no `(` → InvalidFormat at meta_start
#[test]
fn parse_record_no_meta_open_paren() {
    let raw = b"2025-11-17 16:09:41.123 NO_OPEN_PAREN_AT_ALL_HERE body";
    let result = parse_record(raw);
    assert!(result.is_err());
}

/// Record with `(` but no closing `)` → InvalidFormat at meta_end
#[test]
fn parse_record_no_meta_close_paren() {
    let raw = b"2025-11-17 16:09:41.123 (UNCLOSED_META body";
    let result = parse_record(raw);
    assert!(result.is_err());
}

#[test]
fn meta_closing_paren_without_space_then_body_on_next_line() {
    let content = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:app)\nSELECT * FROM T\nEXECTIME: 0(ms) ROWCOUNT: 1(rows) EXEC_ID: 7.\n";
    let rec = parse_record(content).expect("parse ok");
    assert!(rec.sql.trim_start().starts_with("SELECT * FROM T"));
    assert_eq!(rec.exec_id, 7);
}

#[test]
fn test_parse_record_timestamp_validation() {
    use crate::error::ParseError;

    let valid = b"2025-11-17 16:09:41.123 (EP[0]) SELECT";
    let result = parse_record(valid);
    assert!(result.is_ok());

    let bad_ts_no_meta = b"2025-11-17 16:09:41.123 INVALID NO META";
    let result = parse_record(bad_ts_no_meta);
    assert!(matches!(result, Err(ParseError::InvalidFormat { .. })));

    let short = b"2025-11-17 16:0";
    let result = parse_record(short);
    assert!(matches!(result, Err(ParseError::InvalidFormat { .. })));
}

#[test]
fn undecodable_tag_is_consumed_and_text_uses_replacement_characters() {
    let raw = b"2025-11-17 16:09:41.123 (user:\xff) [\xff] SELECT '\xff'";
    for hint in [
        FileEncodingHint::Utf8,
        FileEncodingHint::Auto,
        FileEncodingHint::Gb18030,
    ] {
        let rec = decode::parse(&mut raw.to_vec(), hint, 1).unwrap();
        assert_eq!(rec.tag, None);
        assert_eq!(rec.username, "\u{fffd}");
        assert_eq!(rec.sql, "SELECT '\u{fffd}'");
    }
}

#[test]
fn regression_metric_names_require_a_boundary() {
    for suffix in [
        "PREV_EXEC_ID: 7.",
        "XROWCOUNT: 5(rows)",
        "旧EXECTIME: 8(ms)",
    ] {
        let sql = format!("SELECT 1 -- {suffix} ");
        for tail in ["", "EXECTIME: 3(ms) ROWCOUNT: 1(rows) EXEC_ID: 42."] {
            let rec = parse_record(&record_bytes(&sql, tail)).unwrap();
            assert_eq!(rec.sql, sql);
            if !tail.is_empty() {
                assert_eq!((rec.exec_id, rec.rowcount, rec.exectime), (42, 1, 3.0));
            }
        }
    }
}

#[test]
fn regression_rowcount_overflow_preserves_other_metrics() {
    for count in [
        "4294967295",
        "4294967296",
        "+4294967296",
        "99999999999999999999999",
    ] {
        let tail = format!("EXECTIME: 1500(us) ROWCOUNT: {count}(rows) EXEC_ID: 42.");
        let rec = parse_record(&record_bytes("SELECT 1 ", &tail)).unwrap();
        assert_eq!(rec.sql, "SELECT 1 ");
        assert_eq!(
            (rec.exectime, rec.rowcount, rec.exec_id),
            (1.5, u32::MAX, 42)
        );
    }
}

#[test]
fn regression_complete_trailer_stops_before_comment() {
    let sql = "SELECT 1 -- EXEC_ID: 7. ";
    let rec = parse_record(&record_bytes(
        sql,
        "EXECTIME: 3(ms) ROWCOUNT: 1(rows) EXEC_ID: 42.",
    ))
    .unwrap();
    assert_eq!(rec.sql, sql);
    assert_eq!(rec.exec_id, 42);
}

#[test]
fn regression_metric_key_at_window_edge() {
    for len in 256..=263 {
        let tail = format!("EXEC_ID: 7.{}", " ".repeat(len - "EXEC_ID: 7.".len()));
        for sql in ["SELECT 1 -- PREV_", "SELECT 1 "] {
            let rec = parse_record(&record_bytes(sql, &tail)).unwrap();
            if len == 256 && sql.ends_with(' ') {
                assert_eq!(rec.exec_id, 7);
                assert_eq!(rec.sql, sql);
            } else {
                assert_eq!(rec.sql, format!("{sql}{tail}"));
            }
        }
    }
}

#[test]
fn repeated_leading_metric_keeps_first_value() {
    for tail in [
        "EXECTIME: 10(ms) EXECTIME: 20(ms) ROWCOUNT: 4(rows) EXEC_ID: 7.",
        "ROWCOUNT: 4(rows) ROWCOUNT: 8(rows) EXECTIME: 10(ms) EXEC_ID: 7.",
        "EXEC_ID: 7. EXEC_ID: 8. ROWCOUNT: 4(rows) EXECTIME: 10(ms)",
    ] {
        let rec = parse_record(&record_bytes("SELECT 1 ", tail)).unwrap();
        assert_eq!(rec.sql, "SELECT 1 ");
        assert_eq!((rec.exectime, rec.rowcount, rec.exec_id), (10., 4, 7));
    }
}

#[test]
fn comment_cannot_override_partial_trailer() {
    for sql in [
        "SELECT 1 -- EXEC_ID: 7.\n",
        "SELECT 1 -- old EXEC_ID: 7.\r\n",
        "SELECT 1 -- EXEC_ID: 7. ",
    ] {
        let rec = parse_record(&record_bytes(sql, "EXECTIME: 3(ms) EXEC_ID: 42.")).unwrap();
        assert_eq!(rec.sql, sql);
        assert_eq!((rec.exectime, rec.exec_id), (3., 42));
    }
}

#[test]
fn appname_parentheses_preserve_metadata_and_tag() {
    for name in ["tool(x64)", "tool(a(b))", "tool (x64 build)"] {
        let raw = format!(
            "2025-11-17 16:09:41.123 (EP[0] user:alice appname:{name} ip:10.0.0.1) [SEL] SELECT COUNT(*) FROM T"
        );
        let rec = parse_record(raw.as_bytes()).unwrap();
        assert_eq!(rec.appname, name);
        assert_eq!(rec.client_ip, "10.0.0.1");
        assert_eq!(rec.tag.as_deref(), Some("SEL"));
        assert_eq!(rec.sql, "SELECT COUNT(*) FROM T");
    }
}

#[test]
fn exec_id_overflow_keeps_other_metrics() {
    for (id, expected) in [
        ("9223372036854775808", 0),
        ("-9223372036854775809", 0),
        ("9223372036854775807", i64::MAX),
        ("-9223372036854775808", i64::MIN),
    ] {
        let tail = format!("EXECTIME: 2(ms) ROWCOUNT: 1(rows) EXEC_ID: {id}.");
        let rec = parse_record(&record_bytes("SELECT 1 ", &tail)).unwrap();
        assert_eq!(rec.sql, "SELECT 1 ");
        assert_eq!((rec.exectime, rec.rowcount, rec.exec_id), (2., 1, expected));
    }
    let rec = parse_record(&record_bytes(
        "SELECT 1 -- ",
        "EXEC_ID: 9223372036854775808x.",
    ))
    .unwrap();
    assert!(rec.sql.ends_with("9223372036854775808x."));
}

#[test]
fn quoted_comment_marker_still_allows_repeated_metrics() {
    for sql in ["SELECT '--' ", "SELECT 1 /* -- */ "] {
        let rec = parse_record(&record_bytes(sql, "EXEC_ID: 7. EXEC_ID: 42.")).unwrap();
        assert_eq!(rec.sql, sql);
        assert_eq!(rec.exec_id, 7);
    }
}
