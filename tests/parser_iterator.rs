use dm_database_parser_sqllog::{FileEncodingHint, LogParserBuilder, records};
use std::io::Write;
use tempfile::NamedTempFile;

#[test]
#[cfg(not(miri))]
fn iterator_handles_crlf_and_eof_without_newline() {
    let mut file = NamedTempFile::new().unwrap();
    let rec1 = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:app) SELECT 1\r\n";
    let rec2_no_nl =
        "2025-11-17 16:09:42.123 (EP[0] sess:2 thrd:3 user:u trxid:3 stmt:4 appname:app) SELECT 2";
    write!(file, "{}{}", rec1, rec2_no_nl).unwrap();

    let mut it = records(file.path()).unwrap();

    let r1 = it.next().unwrap().unwrap();
    assert_eq!(r1.ts, "2025-11-17 16:09:41.123");
    assert_eq!(r1.sql, "SELECT 1");

    let r2 = it.next().unwrap().unwrap();
    assert_eq!(r2.ts, "2025-11-17 16:09:42.123");
    assert_eq!(r2.sql, "SELECT 2");

    assert!(it.next().is_none());
}

#[test]
#[cfg(not(miri))]
fn iterator_multiline_detection() {
    let mut file = NamedTempFile::new().unwrap();
    let content = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:app) SELECT\n  *\n  FROM dual\nEXECTIME: 0(ms) ROWCOUNT: 1(rows) EXEC_ID: 1.\n";
    file.write_all(content.as_bytes()).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let mut it = parser.iter().unwrap();
    let r = it.next().unwrap().unwrap();
    assert!(r.sql.contains("FROM dual"));
    assert_eq!(r.rowcount, 1);
}

#[test]
#[cfg(not(miri))]
fn reusable_parser_opens_the_current_file_for_each_iteration() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("active.log");
    let parser = LogParserBuilder::new(&path)
        .encoding_hint(FileEncodingHint::Utf8)
        .build()
        .unwrap();
    assert!(parser.iter().is_err());

    let header = "2025-11-17 16:09:41.123 (EP[0])";
    std::fs::write(&path, format!("{header} SELECT 1\n")).unwrap();
    assert_eq!(
        parser.iter().unwrap().next().unwrap().unwrap().sql,
        "SELECT 1"
    );

    std::fs::rename(&path, directory.path().join("rotated.log")).unwrap();
    std::fs::write(&path, format!("{header} SELECT 2\n")).unwrap();
    assert_eq!(
        parser.iter().unwrap().next().unwrap().unwrap().sql,
        "SELECT 2"
    );
}

#[cfg(not(miri))]
const HEADER: &str = "2025-11-17 16:09:41.123 (EP[0]) ";

#[test]
#[cfg(not(miri))]
fn byte_limit_counts_embedded_newlines_and_multibyte_sql() {
    use dm_database_parser_sqllog::ParseError;

    for ending in ["\n", "\r\n", ""] {
        let mut file = NamedTempFile::new().unwrap();
        let sql = "SELECT\r\n  '达梦'";
        let record = format!("{HEADER}{sql}");
        write!(file, "{record}{ending}").unwrap();

        let iter = |limit| {
            LogParserBuilder::new(file.path())
                .max_record_bytes(limit)
                .records()
                .unwrap()
        };
        assert_eq!(
            iter(record.len()).collect::<Result<Vec<_>, _>>().unwrap()[0].sql,
            sql
        );
        for limit in [0, record.len() - 1] {
            assert_eq!(
                iter(limit).collect::<Vec<_>>(),
                [Err(ParseError::RecordTooLarge {
                    line_number: 1,
                    max_bytes: limit,
                })]
            );
        }
    }
}

#[test]
#[cfg(not(miri))]
fn recovers_after_oversized_lines_and_split_timestamp_prefixes() {
    use dm_database_parser_sqllog::ParseError;

    // 让第三条记录的时间戳和元数据前缀在 64 KiB 读取边界的每个可能位置断开。
    for prefix_len in 0..=33 {
        let mut file = NamedTempFile::new().unwrap();
        let start = format!("{HEADER}first\n{HEADER}SELECT\r\n");
        let padding = 2 * 65536 - prefix_len - start.len() - 1;
        write!(
            file,
            "{start}{}\n{HEADER}after\n{HEADER}{}",
            "x".repeat(padding),
            "y".repeat(200000)
        )
        .unwrap();
        let limit = HEADER.len() + 5;
        let parser = LogParserBuilder::new(file.path())
            .max_record_bytes(limit)
            .build()
            .unwrap();
        let mut logs = parser.iter().unwrap();
        assert_eq!(logs.next().unwrap().unwrap().sql, "first");
        assert_eq!(
            logs.next().unwrap().unwrap_err(),
            ParseError::RecordTooLarge {
                line_number: 2,
                max_bytes: limit
            }
        );
        assert_eq!(logs.next().unwrap().unwrap().sql, "after");
        assert_eq!(
            logs.next().unwrap().unwrap_err(),
            ParseError::RecordTooLarge {
                line_number: 5,
                max_bytes: limit
            }
        );
        assert!(logs.next().is_none());
    }
}

#[test]
#[cfg(not(miri))]
fn unlimited_scan_keeps_long_sql_across_buffer_boundaries() {
    let mut file = NamedTempFile::new().unwrap();
    // 续行的开头、内部及末尾均可能横跨一个 I/O 缓冲区。
    let body = format!(
        "{}\r\n x\n{}{}\nend",
        "a".repeat(65532 - HEADER.len()),
        "b".repeat(65536),
        HEADER
    );
    write!(file, "{HEADER}{body}\n{HEADER}second").unwrap();
    let mut logs = records(file.path()).unwrap();
    assert_eq!(logs.next().unwrap().unwrap().sql, body);
    assert_eq!(logs.next().unwrap().unwrap().sql, "second");
    assert!(logs.next().is_none());
}

#[test]
#[cfg(not(miri))]
fn regression_timestamp_inside_multiline_string() {
    let mut file = NamedTempFile::new().unwrap();
    let sql = "SELECT 'first\n2025-08-12 10:57:09.548 (continued)\n2025-08-12 10:57:09.548 last'";
    write!(file, "{HEADER}{sql}\n{HEADER}SELECT 2").unwrap();
    let rows = records(file.path())
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].sql, sql);
    assert_eq!(rows[1].sql, "SELECT 2");
}

#[test]
#[cfg(not(miri))]
fn regression_recover_spaced_header_after_oversize() {
    let mut file = NamedTempFile::new().unwrap();
    writeln!(file, "{HEADER}{}", "x".repeat(100)).unwrap();
    writeln!(file, "2025-11-17 16:09:41.123 ( EP[1] user:b) SELECT 2").unwrap();
    writeln!(file, "{HEADER}SELECT 3").unwrap();
    let mut rows = LogParserBuilder::new(file.path())
        .max_record_bytes(64)
        .records()
        .unwrap();
    assert!(matches!(
        rows.next(),
        Some(Err(dm_database_parser_sqllog::ParseError::RecordTooLarge {
            line_number: 1,
            ..
        }))
    ));
    let second = rows.next().unwrap().unwrap();
    assert_eq!(
        (second.ep, second.username.as_str(), second.sql.as_str()),
        (1, "b", "SELECT 2")
    );
    assert_eq!(rows.next().unwrap().unwrap().sql, "SELECT 3");
    assert!(rows.next().is_none());
}

#[test]
#[cfg(not(miri))]
fn regression_header_inside_multiline_sql() {
    for (open, close) in [("'it''s", "'"), ("/*", "*/"), ("\"", "\"")] {
        let mut file = NamedTempFile::new().unwrap();
        let sql =
            format!("SELECT {open}\n2025-11-17 16:09:41.123 (user:alice) last\n{HEADER}end{close}");
        write!(file, "{HEADER}{sql}\n{HEADER}SELECT 2").unwrap();
        let rows = records(file.path())
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].sql, sql);
        assert_eq!(rows[1].sql, "SELECT 2");
    }
}

#[test]
#[cfg(not(miri))]
fn complete_metrics_terminate_unclosed_sql() {
    let mut file = NamedTempFile::new().unwrap();
    writeln!(
        file,
        "{HEADER}SELECT 'broken EXECTIME: 0(ms) ROWCOUNT: 0(rows) EXEC_ID: 0."
    )
    .unwrap();
    writeln!(file, "{HEADER}SELECT 2").unwrap();
    let mut rows = records(file.path()).unwrap();
    assert_eq!(rows.next().unwrap().unwrap().sql, "SELECT 'broken ");
    assert_eq!(rows.next().unwrap().unwrap().sql, "SELECT 2");
    assert!(rows.next().is_none());
}
