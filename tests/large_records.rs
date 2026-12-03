#![cfg(not(miri))]

use dm_database_parser_sqllog::{
    DurationValue, ExecutionTime, FileEncodingHint, LogParserBuilder, Sqllog, records,
};
use encoding::{EncoderTrap, Encoding, all::GB18030};
use std::io::Write;
use tempfile::NamedTempFile;

const MIB: usize = 1024 * 1024;
const TS: &str = "2025-08-12 10:57:09.548";

#[test]
fn large_multiline_ora_preserves_sql_and_fields_after_advancing() {
    let mut file = NamedTempFile::new().unwrap();
    let sql = format!("SELECT '开头'\r\n/*{}*/\nFROM 表名 ", "abc".repeat(MIB / 2));
    writeln!(
        file,
        "{TS} (EP[17] sess:S thrd:T user:用户 trxid:42 stmt:7 appname: 客户端 ip:::1) [ORA] : {sql}EXECTIME: 1500(us) ROWCOUNT: 3(rows) EXEC_ID: 99.\r"
    )
    .unwrap();
    write!(file, "{TS} (EP[0]) SELECT 2").unwrap();

    let mut iter = records(file.path()).unwrap();
    let mut first = iter.next().unwrap().unwrap();
    assert_eq!(iter.next().unwrap().unwrap().sql, "SELECT 2");
    assert!(iter.next().is_none());
    assert!(std::mem::take(&mut first.sql) == sql, "SQL body changed");
    assert_eq!(
        first,
        Sqllog {
            ts: TS.into(),
            tag: Some("ORA".into()),
            ep: 17,
            sess_id: "S".into(),
            thrd_id: "T".into(),
            username: "用户".into(),
            trxid: "42".into(),
            statement: "7".into(),
            appname: "客户端".into(),
            client_ip: "::1".into(),
            exectime: 1.5,
            source_exectime: Some(ExecutionTime::Microseconds(DurationValue::Integer(1500))),
            rowcount: 3,
            exec_id: 99,
            ..Sqllog::default()
        }
    );
}

#[test]
fn large_non_utf8_bodies_keep_decoding_and_replacement_behavior() {
    let mut file = NamedTempFile::new().unwrap();
    let prefix = "x".repeat(MIB);
    let gb = GB18030.encode("达梦", EncoderTrap::Strict).unwrap();
    for suffix in [gb.as_slice(), b"\xff"] {
        write!(file, "{TS} (user:u) [SEL] {prefix}").unwrap();
        file.write_all(suffix).unwrap();
        writeln!(file).unwrap();
    }
    writeln!(file, "{TS} (user:u) SELECT 3").unwrap();

    for hint in [FileEncodingHint::Auto, FileEncodingHint::Gb18030] {
        let mut iter = LogParserBuilder::new(file.path())
            .encoding_hint(hint)
            .records()
            .unwrap();
        for expected_suffix in ["达梦", "\u{fffd}"] {
            let record = iter.next().unwrap().unwrap();
            assert_eq!(record.tag.as_deref(), Some("SEL"));
            assert!(
                record.sql.strip_prefix(&prefix) == Some(expected_suffix),
                "body changed with {hint:?}"
            );
        }
        assert_eq!(iter.next().unwrap().unwrap().sql, "SELECT 3");
        assert!(iter.next().is_none());
    }
}

#[test]
fn large_metadata_does_not_keep_its_allocation_in_short_sql() {
    let mut file = NamedTempFile::new().unwrap();
    let app = "a".repeat(MIB + 512);
    writeln!(file, "{TS} (appname:{app} user:tail) [SEL] SELECT 1").unwrap();
    let record = records(file.path()).unwrap().next().unwrap().unwrap();
    assert!(record.appname == app, "application field changed");
    assert_eq!(record.username, "tail");
    assert_eq!(record.sql, "SELECT 1");
    assert!(
        record.sql.capacity() < MIB,
        "short SQL retained the record buffer"
    );
}

#[test]
fn default_sampling_preserves_chinese_at_either_utf8_boundary() {
    let header = format!("{TS} (user:u) ");
    let head = 64 * 1024 - header.len();
    let tail = MIB - 4096;
    // UTF-8 的“达梦”也能被严格 GB18030 解码为其它字符，能检出误判。
    for start in [head - 1, tail - 2] {
        let mut file = NamedTempFile::new().unwrap();
        let sql = format!(
            "{}达梦{}",
            "x".repeat(start),
            "y".repeat(MIB - start - "达梦".len())
        );
        write!(file, "{header}{sql}").unwrap();
        let exact = |iter: &mut dm_database_parser_sqllog::LogIterator| {
            iter.next().unwrap().unwrap().sql == sql
        };
        for hint in [FileEncodingHint::Auto, FileEncodingHint::Utf8] {
            assert!(exact(
                &mut LogParserBuilder::new(file.path())
                    .encoding_hint(hint)
                    .records()
                    .unwrap()
            ));
        }
        assert!(
            exact(&mut records(file.path()).unwrap()),
            "default decoding corrupted bytes at {start}"
        );
    }
}

#[test]
fn default_sampling_handles_gb18030_between_ascii_samples() {
    let mut file = NamedTempFile::new().unwrap();
    let prefix = "x".repeat(MIB);
    write!(file, "{TS} (user:u) {prefix}").unwrap();
    file.write_all(&GB18030.encode("达梦", EncoderTrap::Strict).unwrap())
        .unwrap();
    let suffix = "y".repeat(4096);
    write!(file, "{suffix}").unwrap();
    let sql = records(file.path()).unwrap().next().unwrap().unwrap().sql;
    assert!(
        sql.strip_prefix(&prefix)
            .and_then(|s| s.strip_suffix(&suffix))
            == Some("达梦")
    );
}
