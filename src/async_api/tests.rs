use super::*;

#[test]
fn test_async_error_is_error() {
    let err = AsyncError::Panic("test panic".to_owned());
    assert!(err.to_string().contains("test panic"));
}

#[test]
fn test_async_error_from_parse_error() {
    let parse_err = ParseError::FileNotFound {
        path: "test.log".to_owned(),
    };
    assert!(matches!(AsyncError::from(parse_err), AsyncError::Parse(_)));
}

#[cfg(not(miri))]
mod parse {
    use super::*;
    use crate::FilterBuilder;
    use std::io::Write;
    use tempfile::NamedTempFile;

    fn write_log(contents: &[u8]) -> NamedTempFile {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(contents).unwrap();
        file
    }

    fn record(exectime: f32) -> String {
        format!(
            "2025-11-17 16:09:41.123 (EP[0] sess:1 thrd:2 user:SYSDBA trxid:3 stmt:4 appname:app) \
             SELECT 1\nEXECTIME:{exectime}(ms) ROWCOUNT:1(rows) EXEC_ID:1."
        )
    }

    #[tokio::test]
    async fn test_parse_returns_records() {
        let log = write_log(record(0.1).as_bytes());
        let records = AsyncLogParser::new(log.path()).parse().await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].exectime, 0.1);
    }

    #[tokio::test]
    async fn test_parse_file_not_found_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.log");
        let result = AsyncLogParser::new(missing).parse().await;
        assert!(matches!(
            result,
            Err(AsyncError::Parse(ParseError::IoError(_)))
        ));
    }

    #[tokio::test]
    async fn test_parse_with_filter() {
        let log = write_log(format!("{}\n{}", record(50.0), record(200.0)).as_bytes());
        let filter = FilterBuilder::new().exec_time_gt(100.0).build();
        let records = AsyncLogParser::new(log.path())
            .with_filter(filter)
            .parse()
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].exectime, 200.0);
    }

    #[tokio::test]
    async fn test_encoding_hint_propagated() {
        let prefix = b"2025-11-17 16:09:41.123 (EP[0]) ";
        let gb18030 = b"\xd6\xd0\xce\xc4"; // 中文
        let log = write_log(&[prefix.as_slice(), "中文\n".as_bytes(), prefix, gb18030].concat());

        let records = AsyncLogParser::new(log.path()).parse().await.unwrap();
        let bodies: Vec<_> = records.iter().map(|record| record.sql.as_str()).collect();
        assert_eq!(bodies, ["中文", "中文"]);

        let records = AsyncLogParser::new(log.path())
            .encoding_hint(FileEncodingHint::Utf8)
            .parse()
            .await
            .unwrap();
        assert_eq!(records[1].sql, String::from_utf8_lossy(gb18030));
    }

    #[tokio::test]
    async fn test_parse_error_propagates() {
        let malformed = "2025-11-17 16:09:42.456 missing metadata";
        let log = write_log(format!("{}\n{malformed}", record(50.0)).as_bytes());
        let parser = AsyncLogParser::new(log.path());
        let filter = FilterBuilder::new().exec_time_gt(100.0).build();
        let filtered = AsyncLogParser::new(log.path()).with_filter(filter);

        for parser in [parser, filtered] {
            let error = parser.parse().await.unwrap_err();
            let AsyncError::Parse(error) = error else {
                panic!("unexpected async error: {error}");
            };
            assert_eq!(
                error,
                ParseError::InvalidFormat {
                    line_number: 3,
                    raw: malformed.to_owned(),
                }
            );
        }
    }
}
