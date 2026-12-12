use super::{parse_record, record_bytes};

#[test]
fn performance_metrics_full() {
    let raw = record_bytes(
        "SELECT * FROM T ",
        "EXECTIME: 10.5(ms) ROWCOUNT: 100(rows) EXEC_ID: 999.",
    );
    let rec = parse_record(&raw).unwrap();
    assert!((rec.exectime - 10.5).abs() < 1e-6);
    assert_eq!(rec.rowcount, 100);
    assert_eq!(rec.exec_id, 999);
    assert_eq!(rec.sql, "SELECT * FROM T ");
}

#[test]
fn performance_metrics_no_indicators() {
    let raw = record_bytes("SELECT 1;", "");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 0);
    assert_eq!(rec.exec_id, 0);
    assert_eq!(rec.sql, "SELECT 1;");
}

#[test]
fn performance_metrics_exectime_only() {
    let raw = record_bytes("DELETE FROM T; ", "EXECTIME: 3.5(ms)");
    let rec = parse_record(&raw).unwrap();
    assert!((rec.exectime - 3.5).abs() < 1e-6);
    assert_eq!(rec.rowcount, 0);
    assert_eq!(rec.exec_id, 0);
    assert_eq!(rec.sql, "DELETE FROM T; ");
}

#[test]
fn performance_metrics_rowcount_only() {
    let raw = record_bytes("UPDATE T SET A=1; ", "ROWCOUNT: 10(rows)");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 10);
    assert_eq!(rec.exec_id, 0);
}

#[test]
fn performance_metrics_exec_id_only() {
    let raw = record_bytes("SELECT 1; ", "EXEC_ID: 42.");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 0);
    assert_eq!(rec.exec_id, 42);
}

#[test]
fn early_exit_no_dot_suffix() {
    let raw = record_bytes("SELECT * FROM users WHERE id = 1;", "");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 0);
    assert_eq!(rec.exec_id, 0);
}

#[test]
fn dot_suffix_no_real_indicators_guarded() {
    let raw = record_bytes("SELECT url FROM t WHERE url = 'http://example.com'.", "");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exec_id, 0);
    assert_eq!(rec.exectime, 0.0);
}

#[test]
fn dot_suffix_with_real_indicators() {
    let raw = record_bytes(
        "SELECT 1 FROM T ",
        "EXECTIME: 2.5(ms) ROWCOUNT: 5(rows) EXEC_ID: 77.",
    );
    let rec = parse_record(&raw).unwrap();
    assert!((rec.exectime - 2.5).abs() < 1e-6);
    assert_eq!(rec.rowcount, 5);
    assert_eq!(rec.exec_id, 77);
    assert_eq!(rec.sql, "SELECT 1 FROM T ");
}

#[test]
fn fake_keyword_in_body_plus_real_indicators() {
    let raw = record_bytes(
        "SELECT 'EXECTIME: fake' FROM T ",
        "EXECTIME: 1.0(ms) ROWCOUNT: 3(rows) EXEC_ID: 55.",
    );
    let rec = parse_record(&raw).unwrap();
    assert!((rec.exectime - 1.0).abs() < 1e-6);
    assert_eq!(rec.rowcount, 3);
    assert_eq!(rec.exec_id, 55);
    assert!(rec.sql.contains("EXECTIME: fake"));
}

#[test]
fn multiple_colons_in_body() {
    let raw = record_bytes(
        "SELECT 'http://example.com:8080/path' FROM T ",
        "EXECTIME: 3.0(ms) ROWCOUNT: 1(rows) EXEC_ID: 99.",
    );
    let rec = parse_record(&raw).unwrap();
    assert!((rec.exectime - 3.0).abs() < 1e-6);
    assert_eq!(rec.rowcount, 1);
    assert_eq!(rec.exec_id, 99);
    assert!(rec.sql.contains("http://example.com:8080/path"));
}

#[test]
fn exec_id_only_split_correct() {
    let raw = record_bytes("INSERT INTO T VALUES (1); ", "EXEC_ID: 123.");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.exec_id, 123);
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 0);
    assert_eq!(rec.sql, "INSERT INTO T VALUES (1); ");
}

#[test]
fn body_without_indicators() {
    let raw = record_bytes("SELECT 1;", "");
    let rec = parse_record(&raw).expect("parse ok");
    assert_eq!(rec.sql, "SELECT 1;");
    assert_eq!(rec.exec_id, 0);
    assert_eq!(rec.exectime, 0.0);
    assert_eq!(rec.rowcount, 0);
}

#[test]
fn indicators_exec_id_only() {
    let raw = record_bytes("SELECT 1; ", "EXEC_ID: 42.");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.sql, "SELECT 1; ");
    assert_eq!(rec.exec_id, 42);
}

#[test]
fn indicators_rowcount_only() {
    let raw = record_bytes("UPDATE T SET A=1; ", "ROWCOUNT: 10(rows)");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.sql, "UPDATE T SET A=1; ");
    assert_eq!(rec.rowcount, 10);
}

#[test]
fn indicators_exectime_only() {
    let raw = record_bytes("DELETE FROM T; ", "EXECTIME: 3.5(ms)");
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.sql, "DELETE FROM T; ");
    assert!((rec.exectime - 3.5).abs() < 1e-6);
}

#[test]
fn indicators_permutation_all() {
    let tail = "ROWCOUNT: 5(rows) EXECTIME: 12.25(ms) EXEC_ID: 999.";
    let raw = record_bytes("SELECT * FROM T ", tail);
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.sql, "SELECT * FROM T ");
    assert_eq!(rec.rowcount, 5);
    assert!((rec.exectime - 12.25).abs() < 1e-6);
    assert_eq!(rec.exec_id, 999);
}

#[test]
fn find_indicators_split_exectime_keyword_in_sql_body_no_indicators() {
    let raw = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:0 stmt:0 appname:a) SELECT * FROM t WHERE col = 'EXECTIME: slow'\n";
    let record = parse_record(raw.as_bytes()).unwrap();
    assert_eq!(record.sql, "SELECT * FROM t WHERE col = 'EXECTIME: slow'\n");
    assert_eq!(record.exec_id, 0);
    assert_eq!(record.exectime, 0.0);
}

#[test]
fn find_indicators_split_rowcount_keyword_in_sql_body_no_indicators() {
    let raw = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:0 stmt:0 appname:a) SELECT * FROM t WHERE cnt = 'ROWCOUNT: many'\n";
    let record = parse_record(raw.as_bytes()).unwrap();
    assert_eq!(record.sql, "SELECT * FROM t WHERE cnt = 'ROWCOUNT: many'\n");
    assert_eq!(record.rowcount, 0);
}

#[test]
fn find_indicators_split_exec_id_keyword_in_sql_body_no_indicators() {
    let raw = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:0 stmt:0 appname:a) SELECT EXEC_ID: foo FROM dual\n";
    let record = parse_record(raw.as_bytes()).unwrap();
    assert_eq!(record.sql, "SELECT EXEC_ID: foo FROM dual\n");
    assert_eq!(record.exec_id, 0);
}

#[test]
fn find_indicators_split_keyword_in_body_plus_real_indicators() {
    let raw = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:0 stmt:0 appname:a) SELECT EXECTIME: slow\nEXECTIME: 5.0(ms) ROWCOUNT: 1(rows) EXEC_ID: 99.\n";
    let record = parse_record(raw.as_bytes()).unwrap();
    assert!((record.exectime - 5.0).abs() < 1e-6);
    assert!(record.sql.contains("SELECT"));
}

#[test]
fn find_indicators_split_multiple_keywords_in_body_no_indicators() {
    let raw = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:0 stmt:0 appname:a) EXECTIME: x ROWCOUNT: y EXEC_ID: z\n";
    let record = parse_record(raw.as_bytes()).unwrap();
    assert_eq!(record.sql, "EXECTIME: x ROWCOUNT: y EXEC_ID: z\n");
    assert_eq!(record.exec_id, 0);
    assert_eq!(record.exectime, 0.0);
}

#[test]
fn indicators_not_strictly_formatted_should_not_split_body() {
    let raw = b"2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:app) SELECT 1; EXEC_ID:123";
    let rec = parse_record(raw).unwrap();
    // EXEC_ID:123 无点号结尾，不会被识别为指标，整段作为 SQL body
    assert_eq!(rec.exec_id, 0);
    assert!(rec.sql.ends_with("EXEC_ID:123"));
}

#[test]
fn repeated_metrics_keep_the_first_value_within_the_selected_trailer() {
    let raw = record_bytes(
        "SELECT 'EXECTIME: 999(ms)' ",
        "ROWCOUNT: 4(rows) EXECTIME: 10(ms) EXECTIME: 20(ms) EXEC_ID: 7.",
    );
    let rec = parse_record(&raw).unwrap();
    assert_eq!(rec.sql, "SELECT 'EXECTIME: 999(ms)' ");
    assert_eq!((rec.rowcount, rec.exectime, rec.exec_id), (4, 10.0, 7));
}

#[test]
fn indicators_at_the_trailer_window_boundary() {
    let mut tail = String::from("EXECTIME: 12(ms)");
    tail.push_str(&" ".repeat(255 - tail.len()));
    tail.push('.');
    let rec = parse_record(&record_bytes("X ", &tail)).unwrap();
    assert_eq!((rec.sql.as_str(), rec.exectime), ("X ", 12.0));

    tail.push('.');
    let rec = parse_record(&record_bytes("X ", &tail)).unwrap();
    assert_eq!(rec.sql, format!("X {tail}"));
    assert_eq!(rec.exectime, 0.0);
}

#[test]
fn regression_literal_metrics_before_end_of_sql() {
    for literal in ["EXEC_ID: 7.", "ROWCOUNT: 4(rows)", "EXECTIME: 9(ms)"] {
        let sql = format!("SELECT LENGTH('{literal}') ");
        for tail in ["", "EXEC_ID: 8."] {
            let rec = parse_record(&record_bytes(&sql, tail)).unwrap();
            assert_eq!(rec.sql, sql);
            assert_eq!(rec.exec_id, if tail.is_empty() { 0 } else { 8 });
            assert_eq!((rec.rowcount, rec.source_exectime), (0, None));
        }
    }
}

#[test]
fn regression_zero_valued_metrics() {
    for tail in [
        "EXEC_ID: 0.",
        "ROWCOUNT: 0(rows)",
        "ROWCOUNT: 0(rows) EXEC_ID: 0.",
    ] {
        let rec = parse_record(&record_bytes("SELECT 2 ", tail)).unwrap();
        assert_eq!(rec.sql, "SELECT 2 ");
        assert_eq!((rec.exec_id, rec.rowcount), (0, 0));
    }
}

#[test]
fn invalid_field_stops_at_the_last_valid_suffix() {
    for text in [
        "ROWCOUNT:1(items)",
        "EXECTIME:NaN(ms)",
        "EXEC_ID:9x",
        "EXECTIME:1(m5)",
    ] {
        let body = format!("SELECT 1 {text} ");
        let record = parse_record(&record_bytes(&body, "EXEC_ID:-7.")).unwrap();
        assert_eq!(record.sql, body);
        assert_eq!(record.exec_id, -7);
        assert_eq!((record.rowcount, record.source_exectime), (0, None));
    }
}

#[test]
fn unknown_time_unit_preserves_value_without_inventing_a_unit() {
    let record = parse_record(&record_bytes("X ", "EXECTIME: 2.5(ns)")).unwrap();
    assert_eq!(record.sql, "X ");
    assert_eq!(record.exectime, 2.5);
    assert_eq!(record.source_exectime, None);
}
