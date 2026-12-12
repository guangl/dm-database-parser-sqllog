#![cfg(not(miri))]

use dm_database_parser_sqllog::{
    FileEncodingHint, FilterBuilder, LogParserBuilder, ParseError, Sqllog, records,
};
use encoding::{EncoderTrap, Encoding, all::GB18030};
use std::io::Write;
use tempfile::NamedTempFile;

const TS: &str = "2025-08-12 10:57:09.548";

fn input(bytes: impl AsRef<[u8]>) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(bytes.as_ref()).unwrap();
    file
}

fn single(line: &str) -> Sqllog {
    let file = input(line);
    let mut iter = records(file.path()).unwrap();
    let result = iter.next().unwrap().unwrap();
    assert!(iter.next().is_none());
    result
}

#[test]
fn rejects_non_timestamp_headers_and_sql_parentheses_in_place_of_metadata() {
    let lines = [
        "this is not a timestamp (user:fake) SELECT 0",
        "2025-0X-12 10:57:09.548 (user:fake) SELECT 1",
        "2025-08-12 10:57:09.548 SELECT COUNT(*) FROM t",
        "2025-08-12 10:57:09.548 (user:u SELECT COUNT(*) FROM t",
    ];
    let file = input(format!("{}\n{TS} () ok", lines.join("\n")));
    let mut iter = records(file.path()).unwrap();
    for (i, raw) in lines.into_iter().enumerate() {
        assert_eq!(
            iter.next().unwrap().unwrap_err(),
            ParseError::InvalidFormat {
                line_number: i as u64 + 1,
                raw: raw.into()
            }
        );
    }
    assert_eq!(iter.next().unwrap().unwrap().sql, "ok");
}

#[test]
fn bom_and_leading_blank_lines_do_not_change_timestamps_or_line_numbers() {
    for (prefix, expected_line) in [("\u{feff}", 2), ("\u{feff}\r\n\n", 4), ("\n\r\n\n", 5)] {
        let file = input(format!("{prefix}{TS} () ok\n{TS} bad"));
        let mut iter = records(file.path()).unwrap();
        assert_eq!(iter.next().unwrap().unwrap().ts, TS);
        assert!(
            matches!(iter.next(), Some(Err(ParseError::InvalidFormat {line_number, ..}))
            if line_number == expected_line)
        );
    }
}

#[test]
fn balanced_metadata_and_tab_separator_do_not_consume_sql_functions() {
    let sql = "SELECT count(*) FROM t";
    for gap in [" ", "\t", ""] {
        let row = single(&format!(
            "{TS} (EP[1]\tappname: Data (v2)  Client ip:::1){gap}{sql}"
        ));
        assert_eq!(row.sql, sql);
        assert_eq!(row.appname, "Data (v2)  Client");
        assert_eq!(row.client_ip, "::1");
        assert_eq!(row.ep, 1);
    }
}

#[test]
fn malformed_ep_is_not_parsed_as_a_numeric_prefix() {
    for value in ["12abc", "256", "-1", "3.5"] {
        let row = single(&format!("{TS} (EP[{value}] user:u) ok"));
        assert_eq!((row.ep, row.username.as_str()), (0, "u"));
    }
}

#[test]
fn auto_decodes_each_metadata_value_independently() {
    let mut bytes = format!("{TS} (user:达梦 appname:").into_bytes();
    bytes.extend(GB18030.encode("中文", EncoderTrap::Strict).unwrap());
    bytes.extend_from_slice(b" ip:127.0.0.1) ok");
    let file = input(bytes);
    let row = LogParserBuilder::new(file.path())
        .encoding_hint(FileEncodingHint::Auto)
        .records()
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(row.username, "达梦");
    assert_eq!(row.appname, "中文");
    assert_eq!(row.client_ip, "127.0.0.1");
}

#[test]
fn tags_preserve_body_indentation_and_cannot_cross_lines() {
    for (body, expected) in [
        ("[SEL]    SELECT 1", "   SELECT 1"),
        ("[SEL]\r\n  SELECT 2", "\r\n  SELECT 2"),
        ("[SEL] \tSELECT 3", "\tSELECT 3"),
        ("[ORA] :   SELECT 4", "  SELECT 4"),
    ] {
        assert_eq!(single(&format!("{TS} () {body}")).sql, expected);
    }
    for sql in ["[abc\ndef] SELECT 1", "[] SELECT 2", "[x\ty] SELECT 3"] {
        let row = single(&format!("{TS} () {sql}"));
        assert_eq!(row.tag, None);
        assert_eq!(row.sql, sql);
    }
}

#[test]
fn indicator_names_inside_identifiers_never_truncate_sql() {
    for sql in [
        "SELECT MY_EXEC_ID:42.",
        "SELECT MY_ROWCOUNT:3(rows)",
        "SELECT MYEXECTIME:2(ms)",
    ] {
        for (tail, separator, count) in [("", "", 0), (" ROWCOUNT: 9(rows)", " ", 9)] {
            let row = single(&format!("{TS} () {sql}{tail}"));
            assert_eq!(row.sql, format!("{sql}{separator}"));
            assert_eq!(row.exec_id, 0);
            assert_eq!(row.rowcount, count);
            assert_eq!(row.source_exectime, None);
        }
    }
}

#[test]
fn unsupported_units_cannot_trigger_slow_query_filters() {
    let file = input(format!("{TS} () SELECT 1 EXECTIME: 9000(ns) EXEC_ID: 8."));
    let row = records(file.path()).unwrap().next().unwrap().unwrap();
    assert_eq!(row.source_exectime, None);
    assert_eq!((row.sql.as_str(), row.exec_id), ("SELECT 1 ", 8));
    assert!(!FilterBuilder::new().exec_time_gt(1.0).build().matches(&row));
}

#[test]
fn overflowing_counts_and_ids_do_not_hide_valid_execution_time() {
    let row = single(&format!(
        "{TS} () SELECT 1 EXECTIME: 500(us) ROWCOUNT: 4294967296(rows) EXEC_ID: 9223372036854775808."
    ));
    assert_eq!(row.sql, "SELECT 1 ");
    assert_eq!(
        (row.exectime, row.rowcount, row.exec_id),
        (0.5, u32::MAX, 0)
    );
}

#[test]
fn oversized_record_does_not_swallow_the_next_error_or_unknown_field() {
    let bytes = format!(
        "{TS} () {}\ncontinued\n{TS} bad\n{TS} (new:1 user:u) ok",
        "x".repeat(100_000)
    );
    let file = input(bytes);
    let mut items = LogParserBuilder::new(file.path())
        .max_record_bytes(64)
        .records()
        .unwrap();
    assert!(matches!(
        items.next(),
        Some(Err(ParseError::RecordTooLarge { line_number: 1, .. }))
    ));
    assert!(matches!(
        items.next(),
        Some(Err(ParseError::InvalidFormat { line_number: 3, .. }))
    ));
    let row = items.next().unwrap().unwrap();
    assert_eq!((row.username.as_str(), row.sql.as_str()), ("u", "ok"));
    assert!(items.next().is_none());
}

#[test]
fn format_errors_honor_the_input_encoding_and_keep_only_the_first_line() {
    let raw = format!("{TS} 缺少元数据");
    let bytes = GB18030
        .encode(&format!("{raw}\r\n继续\n{TS} () ok"), EncoderTrap::Strict)
        .unwrap();
    let file = input(bytes);
    for hint in [FileEncodingHint::Auto, FileEncodingHint::Gb18030] {
        let mut items = LogParserBuilder::new(file.path())
            .encoding_hint(hint)
            .records()
            .unwrap();
        assert_eq!(
            items.next().unwrap().unwrap_err(),
            ParseError::InvalidFormat {
                line_number: 1,
                raw: raw.clone()
            }
        );
        assert_eq!(items.next().unwrap().unwrap().sql, "ok");
    }
}

#[test]
fn numeric_limits_and_malformed_suffixes_remain_distinct() {
    let row = single(&format!(
        "{TS} () run;EXECTIME:1e50(ms)ROWCOUNT:{}(rows)EXEC_ID:{}.",
        u32::MAX,
        i64::MIN
    ));
    assert_eq!(row.sql, "run;");
    assert_eq!((row.rowcount, row.exec_id), (u32::MAX, i64::MIN));
    assert_eq!(row.exectime, f32::MAX);
    assert_eq!(
        row.source_exectime.unwrap().into_parts().0.to_string(),
        1e50_f64.to_string()
    );

    for text in [
        "EXEC_ID: 9223372036854775808oops.",
        "EXEC_ID: -.",
        "ROWCOUNT: abc(rows)",
        "EXECTIME: NaN(ms)",
    ] {
        let row = single(&format!("{TS} () run {text}"));
        assert_eq!(row.sql, format!("run {text}"));
    }
}
