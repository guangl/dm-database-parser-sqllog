#![cfg(not(miri))]

use dm_database_parser_sqllog::{FilterBuilder, LogParserBuilder, ParseError, records};
use std::io::Write;
use tempfile::NamedTempFile;

const TS: &str = "2025-11-17 16:09:41.123";
const A: &str = "2025-11-17 16:09:41.123 (EP[0] user:alice)";
const B: &str = "2025-11-17 16:09:42.123 (EP[0] user:bob)";
const C: &str = "2025-11-17 16:09:43.123 (EP[0] user:carol)";
const METRICS: &str = "EXECTIME: 5(ms) ROWCOUNT: 1(rows) EXEC_ID: 42.";

fn log(data: &str) -> NamedTempFile {
    let mut file = NamedTempFile::new().unwrap();
    file.write_all(data.as_bytes()).unwrap();
    file
}

#[test]
fn unclosed_sql_cannot_take_another_users_metrics() {
    for open in ["'", "\"", "/*"] {
        for tail in ["", " EXEC_ID: 7."] {
            let file = log(&format!(
                "{A} SELECT {open}broken{tail}\n{B} SELECT 2 {METRICS}\n{C} SELECT 3"
            ));
            let rows = records(file.path())
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0].exec_id, if tail.is_empty() { 0 } else { 7 });
            assert_eq!(
                (
                    rows[1].username.as_str(),
                    rows[1].sql.as_str(),
                    rows[1].exec_id
                ),
                ("bob", "SELECT 2 ", 42)
            );
            assert_eq!(rows[2].username, "carol");
        }
    }
    let file = log(&format!("{A} SELECT 'broken\n{B} SELECT 2\n{C} SELECT 3"));
    assert_eq!(records(file.path()).unwrap().skip_errors().count(), 3);
}

#[test]
fn oversized_sql_skips_timestamp_continuations_and_recovers_across_buffers() {
    for before_boundary in [0, 1, 23, 25, 28, 33, 40, 60, 512] {
        let mut data = format!(
            "{A} SELECT '{}\n{TS}  more text\n{TS} (continued) tail'\n",
            "x".repeat(130)
        );
        data.insert_str(
            A.len() + 9,
            &"x".repeat(65536 - before_boundary - data.len()),
        );
        let file = log(&format!(
            "{data}2025-11-17 16:09:42.123   (  user:bob) SELECT 2\n{C} SELECT 3"
        ));
        let mut rows = LogParserBuilder::new(file.path())
            .max_record_bytes(128)
            .records()
            .unwrap();
        assert_eq!(
            rows.next().unwrap().unwrap_err(),
            ParseError::RecordTooLarge {
                line_number: 1,
                max_bytes: 128
            }
        );
        assert_eq!(rows.next().unwrap().unwrap().username, "bob");
        assert_eq!(rows.next().unwrap().unwrap().username, "carol");
        assert!(rows.next().is_none());
    }
}

#[test]
fn metrics_in_multiline_text_do_not_end_the_record() {
    for (open, close) in [("'", "'"), ("/*", "*/")] {
        let sql = format!("SELECT {open}copied {METRICS}\n{TS} next line{close}");
        let file = log(&format!("{A} {sql}\n{B} SELECT 2"));
        let rows = records(file.path())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].sql, sql);
        assert_eq!(rows[0].exec_id, 0);
    }
}

#[test]
fn bom_does_not_change_timestamp_filter_or_record_size() {
    let line = format!("{A} SELECT 1");
    let file = log(&format!("\u{feff}{line}\r\n{B} SELECT 2"));
    let filter = FilterBuilder::new()
        .ts_between(TS, "2025-11-17 23:59:59.999")
        .build();
    let rows = LogParserBuilder::new(file.path())
        .max_record_bytes(line.len())
        .records()
        .unwrap()
        .apply_filter_keep_errors(filter)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].ts, TS);
}

#[test]
fn invalid_dates_are_not_successful_records() {
    for bad in [
        "bad data 0123456789 junk (stuff) no timestamp",
        "20aa-bb-cc dd:ee:ff.ggg (EP[0]) X",
        "2025-02-29 16:09:41.123 (EP[0]) X",
        "2025-12-01 24:00:00.000 (EP[0]) X",
    ] {
        let file = log(&format!("{bad}\n{B} SELECT 2"));
        let mut rows = records(file.path()).unwrap();
        assert!(
            matches!(
                rows.next(),
                Some(Err(ParseError::InvalidFormat { line_number: 1, .. }))
            ),
            "{bad}"
        );
        assert_eq!(rows.next().unwrap().unwrap().username, "bob");
    }
    let sql = "SELECT 1\n20aa-bb-cc dd:ee:ff.ggg (literal) tail";
    let file = log(&format!(
        "2024-02-29 23:59:59.999 (EP[0]) {sql}\n{B} SELECT 2"
    ));
    let mut rows = records(file.path()).unwrap();
    assert_eq!(rows.next().unwrap().unwrap().sql, sql);
    assert_eq!(rows.next().unwrap().unwrap().username, "bob");
}

#[cfg(feature = "async")]
#[tokio::test]
async fn default_decoding_keeps_gb18030_user_for_sync_batch_and_stream() {
    use dm_database_parser_sqllog::AsyncLogParser;
    use std::num::NonZeroUsize;
    let mut file = NamedTempFile::new().unwrap();
    // “鲁”单独解码也是有效的 UTF-8（³），而 SQL 中的“中文”能确定文件编码。
    file.write_all(b"2025-11-17 16:09:41.123 (EP[0] user:\xc2\xb3) SELECT '\xd6\xd0\xce\xc4'\n")
        .unwrap();
    let sync = records(file.path()).unwrap().next().unwrap().unwrap();
    assert_eq!(sync.username, "鲁");
    let parser = || {
        AsyncLogParser::new(file.path()).with_filter(FilterBuilder::new().username_eq("鲁").build())
    };
    assert_eq!(parser().parse().await.unwrap(), std::slice::from_ref(&sync));
    let mut stream = parser().stream(NonZeroUsize::MIN);
    assert_eq!(stream.recv().await.unwrap().unwrap(), sync);
    assert!(stream.recv().await.is_none());
}

#[test]
fn quoted_following_record_is_not_part_of_broken_sql() {
    for sql in [
        "SELECT 'a--b'".to_owned(),
        format!("SELECT '{}'", "x".repeat(65536)),
    ] {
        let file = log(&format!("{A} SELECT 'broken\n{B} {sql}\n{C} SELECT 3"));
        let mut rows = records(file.path()).unwrap();
        assert_eq!(rows.next().unwrap().unwrap().sql, "SELECT 'broken");
        let bob = rows.next().unwrap().unwrap();
        assert_eq!(bob.username, "bob");
        assert!(bob.sql == sql);
        assert_eq!(rows.next().unwrap().unwrap().username, "carol");
    }
}

#[test]
fn malformed_timestamp_with_metadata_inside_string_is_text() {
    let sql = "SELECT 'first\n2025-02-29 10:00:00.000 (EP[0]) last'";
    let file = log(&format!("{A} {sql}\n{B} SELECT 2"));
    let mut rows = records(file.path()).unwrap();
    assert_eq!(rows.next().unwrap().unwrap().sql, sql);
    assert_eq!(rows.next().unwrap().unwrap().username, "bob");
}

#[test]
fn one_byte_over_limit_does_not_restart_on_a_continuation() {
    let first = format!("{A} SELECT 12345");
    let file = log(&format!(
        "{first}\n{TS} (continued) more text\n{B} SELECT 2"
    ));
    let mut rows = LogParserBuilder::new(file.path())
        .max_record_bytes(first.len() - 1)
        .records()
        .unwrap();
    assert!(matches!(
        rows.next(),
        Some(Err(ParseError::RecordTooLarge { line_number: 1, .. }))
    ));
    assert_eq!(rows.next().unwrap().unwrap().username, "bob");
    assert!(rows.next().is_none());
}

#[test]
fn new_statement_can_contain_its_own_block_comment() {
    for sql in ["SELECT /* hint */ 2", "SELECT '*/'"] {
        let file = log(&format!("{A} SELECT /* broken\n{B} {sql}\n{C} SELECT 3"));
        let mut rows = records(file.path()).unwrap();
        assert_eq!(rows.next().unwrap().unwrap().sql, "SELECT /* broken");
        assert_eq!(rows.next().unwrap().unwrap().sql, sql);
        assert_eq!(rows.next().unwrap().unwrap().username, "carol");
    }
}

#[cfg(feature = "async")]
#[tokio::test]
async fn mixed_file_uses_the_whole_record_to_disambiguate_username() {
    use dm_database_parser_sqllog::AsyncLogParser;
    let mut file = log(&format!("{A} SELECT '中文'\n"));
    file.write_all(b"2025-11-17 16:09:42.123 (EP[0] user:\xc2\xb3) SELECT '\xd6\xd0\xce\xc4'\n")
        .unwrap();
    let rows = records(file.path())
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows[0].sql, "SELECT '中文'");
    assert_eq!(rows[1].username, "鲁");
    assert_eq!(rows[1].sql, rows[0].sql);
    assert_eq!(
        AsyncLogParser::new(file.path()).parse().await.unwrap(),
        rows
    );
}

#[cfg(feature = "async")]
#[tokio::test]
async fn filtered_stream_preserves_record_owner_and_error_order() {
    use dm_database_parser_sqllog::{AsyncError, AsyncLogParser};
    use std::num::NonZeroUsize;
    let file = log(&format!(
        "{A} SELECT 'broken EXEC_ID: 7.\n{B} SELECT 2 {METRICS}\n{C} SELECT '{}\n{TS} (continued) tail'\n{B} SELECT 4",
        "x".repeat(130)
    ));
    let mut rows = AsyncLogParser::new(file.path())
        .max_record_bytes(128)
        .with_filter(FilterBuilder::new().username_eq("bob").build())
        .stream(NonZeroUsize::MIN);
    let first = rows.recv().await.unwrap().unwrap();
    assert_eq!((first.sql.as_str(), first.exec_id), ("SELECT 2 ", 42));
    assert!(matches!(
        rows.recv().await,
        Some(Err(AsyncError::Parse(ParseError::RecordTooLarge {
            line_number: 3,
            ..
        })))
    ));
    assert_eq!(rows.recv().await.unwrap().unwrap().sql, "SELECT 4");
    assert!(rows.recv().await.is_none());
}
