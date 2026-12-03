use dm_database_parser_sqllog::{DurationValue, ExecutionTime, FilterBuilder, LogParserBuilder};
use std::io::Write;
use tempfile::NamedTempFile;

#[test]
#[cfg(not(miri))]
fn mixed_exec_time_units_use_millisecond_thresholds() {
    let mut file = NamedTempFile::new().unwrap();
    for (id, time) in [(1, "0.5(ms)"), (2, "500(us)"), (3, "499.5(us)")] {
        writeln!(file, "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT {id} EXECTIME: {time} ROWCOUNT: 1(rows) EXEC_ID: {id}.").unwrap();
    }

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let records: Vec<_> = parser
        .iter()
        .unwrap()
        .filter_by_exec_time(0.5)
        .collect::<Result<_, _>>()
        .unwrap();
    let filter = FilterBuilder::new().exec_time_gte(0.5).build();
    let combined: Vec<_> = parser
        .iter()
        .unwrap()
        .apply_filter(filter)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records, combined);

    let times: Vec<_> = records
        .iter()
        .map(|r| (r.exec_id, r.exectime, r.source_exectime))
        .collect();
    let ms = ExecutionTime::Milliseconds(DurationValue::Fractional(0.5));
    let us = ExecutionTime::Microseconds(DurationValue::Integer(500));
    assert_eq!(times, [(1, 0.5, Some(ms)), (2, 0.5, Some(us))]);
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_exec_time_filters_low_exec_time() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 = "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 1 EXECTIME: 5(ms) ROWCOUNT: 1(rows) EXEC_ID: 1.\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 2 EXECTIME: 200(ms) ROWCOUNT: 1(rows) EXEC_ID: 2.\n";
    let r3 =
        "2025-11-17 16:09:41.300 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 3\n";
    write!(file, "{}{}{}", r1, r2, r3).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser.iter().unwrap().filter_by_exec_time(100.0).collect();

    assert_eq!(results.len(), 1);
    let record = results[0].as_ref().unwrap();
    assert!(record.sql.contains("SELECT 2"));
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_exec_time_keeps_high_exec_time() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 = "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 1 EXECTIME: 150(ms) ROWCOUNT: 1(rows) EXEC_ID: 1.\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 2 EXECTIME: 300(ms) ROWCOUNT: 1(rows) EXEC_ID: 2.\n";
    write!(file, "{}{}", r1, r2).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser.iter().unwrap().filter_by_exec_time(100.0).collect();

    assert_eq!(results.len(), 2);
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_exec_time_empty_when_all_below() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 = "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 1 EXECTIME: 5(ms) ROWCOUNT: 1(rows) EXEC_ID: 1.\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 2 EXECTIME: 50(ms) ROWCOUNT: 1(rows) EXEC_ID: 2.\n";
    write!(file, "{}{}", r1, r2).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser.iter().unwrap().filter_by_exec_time(100.0).collect();

    assert_eq!(results.len(), 0);
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_sql_contains_matches() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 =
        "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 1\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) INSERT INTO t VALUES (1)\n";
    let r3 =
        "2025-11-17 16:09:41.300 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) select 1\n";
    write!(file, "{}{}{}", r1, r2, r3).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser
        .iter()
        .unwrap()
        .filter_by_sql_contains("SELECT")
        .collect();

    assert_eq!(results.len(), 1);
    let record = results[0].as_ref().unwrap();
    assert!(record.sql.contains("SELECT"));
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_sql_contains_empty_when_no_match() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 = "2025-11-17 16:09:41.100 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) INSERT INTO t VALUES (1)\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) UPDATE t SET x=2\n";
    write!(file, "{}{}", r1, r2).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser
        .iter()
        .unwrap()
        .filter_by_sql_contains("SELECT")
        .collect();

    assert_eq!(results.len(), 0);
}

#[test]
#[cfg(not(miri))]
fn test_filter_by_sql_contains_skips_parse_errors() {
    let mut file = NamedTempFile::new().unwrap();
    let r1 = "this is not a valid log record\n";
    let r2 = "2025-11-17 16:09:41.200 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT * FROM users\n";
    write!(file, "{}{}", r1, r2).unwrap();

    let parser = LogParserBuilder::new(file.path()).build().unwrap();
    let results: Vec<_> = parser
        .iter()
        .unwrap()
        .filter_by_sql_contains("SELECT")
        .collect();

    assert_eq!(results.len(), 1);
    let record = results[0].as_ref().unwrap();
    assert!(record.sql.contains("SELECT"));
}
