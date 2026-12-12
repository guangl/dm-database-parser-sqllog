#![cfg(not(miri))]

use crate::{FileEncodingHint, LogParserBuilder, ParseError};

#[test]
fn test_builder_encoding_hint_utf8() {
    use std::io::Write;
    use tempfile::NamedTempFile;

    let mut tmp = NamedTempFile::new().expect("tmp");
    write!(
        tmp,
        "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:u trxid:3 stmt:4 appname:a) SELECT 1"
    )
    .unwrap();
    tmp.as_file().sync_all().unwrap();

    let parser = LogParserBuilder::new(tmp.path())
        .encoding_hint(FileEncodingHint::Utf8)
        .build()
        .expect("build");
    let record = parser.iter().unwrap().next().unwrap().unwrap();
    assert_eq!(record.ts, "2025-11-17 16:09:41.123");
    assert!(record.sql.contains("SELECT 1"));
}

#[test]
fn test_builder_file_not_found() {
    let result = LogParserBuilder::new("/nonexistent/path.log").build();
    assert!(result.is_err());
    match result {
        Err(ParseError::IoError(_)) => {}
        _ => panic!("Expected IoError on nonexistent file"),
    }
}

#[test]
fn file_encoding_detection_gb18030() {
    use ::encoding::all::GB18030;
    use ::encoding::{EncoderTrap, Encoding};
    use std::io::Write;
    use tempfile::NamedTempFile;

    let username = "用户";
    let user_bytes = GB18030
        .encode(username, EncoderTrap::Strict)
        .expect("encode");

    let mut line: Vec<u8> = b"2025-11-17 16:09:41.123 (EP[2] sess:0xABC thrd:777 user:".to_vec();
    line.extend_from_slice(&user_bytes);
    line.extend_from_slice(b" trxid:0 stmt:0x2 appname:cli) SELECT\n");

    let mut tmp = NamedTempFile::new().expect("tmp");
    tmp.write_all(&line).expect("write");
    tmp.as_file().sync_all().expect("sync");

    let parser = LogParserBuilder::new(tmp.path()).build().expect("open");
    let rec = parser.iter().unwrap().next().unwrap().unwrap();
    assert_eq!(rec.username, username);
}

#[test]
fn encoding_detection_gb18030_after_64kb_boundary() {
    use ::encoding::all::GB18030;
    use ::encoding::{EncoderTrap, Encoding};
    use std::io::Write;
    use tempfile::NamedTempFile;

    let ascii_record = "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:ascii trxid:0 stmt:0 appname:app) SELECT 1;\n";
    let repeat_count = 65536 / ascii_record.len() + 2;

    let username = "用户";
    let user_bytes = GB18030.encode(username, EncoderTrap::Strict).unwrap();
    let mut gb_line: Vec<u8> = b"2025-11-17 16:09:42.000 (EP[0] sess:2 thrd:2 user:".to_vec();
    gb_line.extend_from_slice(&user_bytes);
    gb_line.extend_from_slice(b" trxid:0 stmt:0 appname:app) SELECT 2;\n");

    let mut tmp = NamedTempFile::new().unwrap();
    for _ in 0..repeat_count {
        tmp.write_all(ascii_record.as_bytes()).unwrap();
    }
    tmp.write_all(&gb_line).unwrap();
    tmp.as_file().sync_all().unwrap();

    let parser = LogParserBuilder::new(tmp.path()).build().unwrap();
    let records: Vec<_> = parser.iter().unwrap().collect();
    let last = records.last().unwrap().as_ref().unwrap();
    assert_eq!(last.username, username);
}

#[test]
fn file_encoding_detection_utf8() {
    use std::io::Write;
    use tempfile::NamedTempFile;

    let username = "用户";
    let user_bytes = username.as_bytes();

    let mut line: Vec<u8> = b"2025-11-17 16:09:41.123 (EP[2] sess:0xABC thrd:777 user:".to_vec();
    line.extend_from_slice(user_bytes);
    line.extend_from_slice(b" trxid:0 stmt:0x2 appname:cli) SELECT\n");

    let mut tmp = NamedTempFile::new().expect("tmp");
    tmp.write_all(&line).expect("write");
    tmp.as_file().sync_all().expect("sync");

    let parser = LogParserBuilder::new(tmp.path()).build().expect("open");
    let rec = parser.iter().unwrap().next().unwrap().unwrap();
    assert_eq!(rec.username, username);
}

#[test]
fn iterator_stays_at_eof_after_returning_the_final_record() {
    use std::io::Write;
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let header = "2025-11-17 16:09:41.123 (EP[0])";
    write!(file, "{header} SELECT 1").unwrap();
    let mut iter = crate::records(file.path()).unwrap();
    assert_eq!(iter.next().unwrap().unwrap().sql, "SELECT 1");

    write!(file, "\n{header} SELECT 2").unwrap();
    assert!(iter.next().is_none());
    assert!(iter.next().is_none());
    assert_eq!(crate::records(file.path()).unwrap().count(), 2);
}
