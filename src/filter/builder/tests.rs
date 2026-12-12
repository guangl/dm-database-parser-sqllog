use super::*;

fn make_record() -> Sqllog {
    Sqllog {
        ts: "2024-06-01 10:00:00.000".to_string(),
        tag: Some("SEL".to_string()),
        ep: 2,
        sess_id: "0xABC".to_string(),
        thrd_id: "123".to_string(),
        username: "alice".to_string(),
        trxid: "0".to_string(),
        statement: "0x1".to_string(),
        appname: "myapp".to_string(),
        client_ip: "10.0.0.1".to_string(),
        sql: "SELECT * FROM users".to_string(),
        exectime: 150.0,
        source_exectime: None,
        rowcount: 10,
        exec_id: 999,
    }
}

// ── FILTER-01: ts 范围 ──

#[test]
fn test_ts_gt() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .ts_gt("2024-05-31")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .ts_gt("2024-06-01 10:00:00.000")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_ts_gte() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .ts_gte("2024-06-01 10:00:00.000")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .ts_gte("2024-06-01 10:00:00.001")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_ts_lt() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .ts_lt("2024-06-02")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .ts_lt("2024-06-01 10:00:00.000")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_ts_lte() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .ts_lte("2024-06-01 10:00:00.000")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .ts_lte("2024-06-01 09:59:59.999")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_ts_between() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .ts_between("2024-06-01 10:00:00.000", "2024-06-01 11:00:00.000")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .ts_between("2024-06-01 10:00:00.001", "2024-06-01 11:00:00.000")
            .build()
            .matches(&record)
    );
}

#[test]
#[should_panic(expected = "ts_between: start")]
fn test_ts_between_panics_on_invalid_range() {
    FilterBuilder::new()
        .ts_between("2024-06-02", "2024-06-01")
        .build();
}

// ── FILTER-02: tag ──

#[test]
fn test_tag_eq() {
    let record = make_record();
    assert!(FilterBuilder::new().tag_eq("SEL").build().matches(&record));
    assert!(!FilterBuilder::new().tag_eq("ORA").build().matches(&record));
}

// ── FILTER-03: ep ──

#[test]
fn test_ep_eq() {
    let record = make_record();
    assert!(FilterBuilder::new().ep_eq(2).build().matches(&record));
    assert!(!FilterBuilder::new().ep_eq(3).build().matches(&record));
}

// ── FILTER-04: 七个字符串元数据字段 ──

#[test]
fn test_sess_id_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .sess_id_eq("0xABC")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .sess_id_eq("0xXYZ")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_thrd_id_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .thrd_id_eq("123")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .thrd_id_eq("999")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_username_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .username_eq("alice")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .username_eq("bob")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_trxid_eq() {
    let record = make_record();
    assert!(FilterBuilder::new().trxid_eq("0").build().matches(&record));
    assert!(!FilterBuilder::new().trxid_eq("99").build().matches(&record));
}

#[test]
fn test_statement_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .statement_eq("0x1")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .statement_eq("0x2")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_appname_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .appname_eq("myapp")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .appname_eq("other")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_client_ip_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .client_ip_eq("10.0.0.1")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .client_ip_eq("192.168.0.1")
            .build()
            .matches(&record)
    );
}

// ── FILTER-05: sql ──

#[test]
fn test_sql_contains() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .sql_contains("SELECT")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .sql_contains("INSERT")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_sql_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .sql_eq("SELECT * FROM users")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .sql_eq("SELECT 1")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_sql_starts_with() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .sql_starts_with("SELECT")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .sql_starts_with("UPDATE")
            .build()
            .matches(&record)
    );
}

#[test]
fn test_sql_ends_with() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .sql_ends_with("users")
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .sql_ends_with("orders")
            .build()
            .matches(&record)
    );
}

// ── FILTER-06: exectime ──

#[test]
fn test_exec_time_gt() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .exec_time_gt(100.0)
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .exec_time_gt(200.0)
            .build()
            .matches(&record)
    );
}

#[test]
fn test_exec_time_lt() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .exec_time_lt(200.0)
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .exec_time_lt(100.0)
            .build()
            .matches(&record)
    );
}

#[test]
fn test_exec_time_between() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .exec_time_between(100.0, 200.0)
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .exec_time_between(200.0, 300.0)
            .build()
            .matches(&record)
    );
}

// ── FILTER-07: rowcount ──

#[test]
fn test_rowcount_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .rowcount_eq(10)
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .rowcount_eq(99)
            .build()
            .matches(&record)
    );
}

#[test]
fn test_rowcount_gt() {
    let record = make_record();
    assert!(FilterBuilder::new().rowcount_gt(5).build().matches(&record));
    assert!(
        !FilterBuilder::new()
            .rowcount_gt(10)
            .build()
            .matches(&record)
    );
}

#[test]
fn test_rowcount_lt() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .rowcount_lt(20)
            .build()
            .matches(&record)
    );
    assert!(
        !FilterBuilder::new()
            .rowcount_lt(10)
            .build()
            .matches(&record)
    );
}

// ── FILTER-08: exec_id ──

#[test]
fn test_exec_id_eq() {
    let record = make_record();
    assert!(
        FilterBuilder::new()
            .exec_id_eq(999)
            .build()
            .matches(&record)
    );
    assert!(!FilterBuilder::new().exec_id_eq(0).build().matches(&record));
}

// ── FILTER-09: AND 语义 ──

#[test]
fn test_empty_filter_matches_all() {
    let record = make_record();
    assert!(FilterBuilder::new().build().matches(&record));
}

#[test]
fn test_multiple_predicates_all_must_pass() {
    let record = make_record();
    let filter = FilterBuilder::new()
        .exec_time_gt(100.0)
        .sql_contains("SELECT")
        .username_eq("alice")
        .build();
    assert!(filter.matches(&record));

    // 其中一个不满足（exectime 150.0 < 200.0），整体 false
    let strict = FilterBuilder::new()
        .username_eq("alice")
        .exec_time_gt(200.0)
        .build();
    assert!(!strict.matches(&record));
}

#[test]
fn test_and_semantics_short_circuit() {
    let record = make_record();
    // 第一条件不满足（username 不匹配），短路返回 false
    let filter = FilterBuilder::new()
        .username_eq("bob")
        .add(|_| panic!("predicates after a failed condition must not run"))
        .build();
    assert!(!filter.matches(&record));
}

#[test]
fn test_default_is_same_as_new() {
    let record = make_record();
    assert!(FilterBuilder::default().build().matches(&record));
}

#[cfg(all(feature = "async", not(miri)))]
#[tokio::test]
async fn async_parser_reports_panics_from_filter_predicates() {
    use crate::{AsyncError, AsyncLogParser};
    use std::io::Write;

    let mut log = tempfile::NamedTempFile::new().unwrap();
    writeln!(log, "2025-11-17 16:09:41.123 (EP[0]) SELECT 1").unwrap();

    let filter = FilterBuilder::new()
        .add(|_| panic!("test predicate"))
        .build();
    let result = AsyncLogParser::new(log.path())
        .with_filter(filter)
        .parse()
        .await;
    assert!(
        matches!(result, Err(AsyncError::Panic(message)) if message.contains("test predicate"))
    );
}

#[cfg(all(feature = "async", not(miri)))]
#[tokio::test]
async fn cancelling_batch_stops_before_the_next_predicate_call() {
    use crate::AsyncLogParser;
    use std::{io::Write, sync::Mutex};

    let mut log = tempfile::NamedTempFile::new().unwrap();
    for i in 1..=3 {
        writeln!(log, "2025-11-17 16:09:41.123 (EP[0]) SELECT {i}").unwrap();
    }

    // 把阻塞线程停在第一条记录上，确保取消发生在解析过程中。
    let (entered, mut calls) = tokio::sync::mpsc::unbounded_channel();
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let filter = FilterBuilder::new()
        .add(move |_| {
            entered.send(()).unwrap();
            let _ = wait.lock().unwrap().recv();
            false
        })
        .build();
    let batch = tokio::spawn(AsyncLogParser::new(log.path()).with_filter(filter).parse());
    assert_eq!(calls.recv().await, Some(()));
    batch.abort();
    assert!(batch.await.unwrap_err().is_cancelled());
    drop(release);
    assert_eq!(calls.recv().await, None);
}
