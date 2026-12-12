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

    #[tokio::test]
    async fn stream_preserves_order_and_errors_with_filter() {
        let malformed = "2025-11-17 16:09:42.456 missing metadata";
        let log = write_log(
            [
                record(150.0),
                record(1.0),
                malformed.to_owned(),
                record(200.0),
            ]
            .join("\n")
            .as_bytes(),
        );
        let filter = FilterBuilder::new().exec_time_gt(100.0).build();
        let mut logs = AsyncLogParser::new(log.path())
            .with_filter(filter)
            .stream(NonZeroUsize::MIN);
        assert_eq!(logs.recv().await.unwrap().unwrap().exectime, 150.0);
        assert!(matches!(
            logs.recv().await,
            Some(Err(AsyncError::Parse(ParseError::InvalidFormat {
                line_number: 5,
                ..
            })))
        ));
        assert_eq!(logs.recv().await.unwrap().unwrap().exectime, 200.0);
        assert!(logs.recv().await.is_none());
        assert!(logs.recv().await.is_none());
    }

    #[tokio::test]
    async fn stream_reports_open_error_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut logs =
            AsyncLogParser::new(dir.path().join("missing.log")).stream(NonZeroUsize::MIN);
        assert!(matches!(
            logs.recv().await,
            Some(Err(AsyncError::Parse(ParseError::IoError(_))))
        ));
        assert!(logs.recv().await.is_none());
    }

    #[tokio::test]
    async fn record_limit_applies_to_stream_and_batch() {
        let prefix = "2025-11-17 16:09:41.123 (EP[0]) ";
        let sql = format!("{prefix}{}\n{prefix}ok", "X".repeat(80));
        let log = write_log(sql.as_bytes());
        let parser = || AsyncLogParser::new(log.path()).max_record_bytes(64);
        let mut logs = parser().stream(NonZeroUsize::MIN);
        assert!(matches!(logs.recv().await, Some(Err(AsyncError::Parse(_)))));
        assert_eq!(logs.recv().await.unwrap().unwrap().sql, "ok");
        assert!(logs.recv().await.is_none());
        assert!(matches!(parser().parse().await, Err(AsyncError::Parse(_))));
    }

    #[test]
    fn cancellation_is_checked_even_between_filtered_out_records() {
        let log =
            write_log(format!("{}\n{}\n{}", record(1.0), record(2.0), record(3.0)).as_bytes());
        let records = crate::records(log.path()).unwrap();
        let filter = FilterBuilder::new().exec_time_gt(2.0).build();
        let mut checks = 0;
        let items: Vec<_> = records
            .filter_until(filter, || {
                checks += 1;
                checks == 2
            })
            .collect();
        assert!(items.is_empty());
        assert_eq!(checks, 2);
    }

    #[tokio::test]
    async fn batch_and_stream_preserve_the_same_filtered_multiline_sql() {
        let log = write_log(format!(
            "{}\n2025-11-17 16:09:42.123 (appname: Data (v1) Client) [SEL] \n  SELECT 2 EXECTIME: 2200(us) ROWCOUNT: 4294967296(rows) EXEC_ID: 9.",
            record(1.0)
        ).as_bytes());
        let filter = || FilterBuilder::new().exec_time_gt(2.0).build();
        let parser = || AsyncLogParser::new(log.path()).with_filter(filter());
        let expected = crate::records(log.path())
            .unwrap()
            .apply_filter_keep_errors(filter())
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(expected.len(), 1);
        assert_eq!(expected[0].sql, "\n  SELECT 2 ");
        assert_eq!(parser().parse().await.unwrap(), expected);
        let mut stream = parser().stream(NonZeroUsize::MIN);
        assert_eq!(stream.recv().await.unwrap().unwrap(), expected[0]);
        assert!(stream.recv().await.is_none());
    }

    #[test]
    fn closed_stream_does_not_open_the_input() {
        let directory = tempfile::tempdir().unwrap();
        let parser = AsyncLogParser::new(directory.path().join("missing.log"));
        let (sender, receiver) = mpsc::channel(1);
        drop(receiver);
        parser.send_records(sender).unwrap();
    }

    #[tokio::test]
    async fn stream_and_sync_filter_preserve_the_same_errors_and_values() {
        let input = [
            record(5.0),
            "2025-11-17 16:09:43.456 missing metadata".into(),
            record(20.0),
            record(30.0) + &"x".repeat(256),
            record(10.0),
        ]
        .join("\r\n");
        let log = write_log(input.as_bytes());
        let filter = || FilterBuilder::new().exec_time_gte(10.0).build();
        let expected = LogParserBuilder::new(log.path())
            .encoding_hint(FileEncodingHint::Auto)
            .max_record_bytes(180)
            .records()
            .unwrap()
            .apply_filter_keep_errors(filter())
            .collect::<Vec<_>>();
        assert!(matches!(
            expected.as_slice(),
            [
                Err(ParseError::InvalidFormat { line_number: 3, .. }),
                Ok(_),
                Err(ParseError::RecordTooLarge { line_number: 6, .. }),
                Ok(_)
            ]
        ));

        let parser = || {
            AsyncLogParser::new(log.path())
                .max_record_bytes(180)
                .with_filter(filter())
        };
        let mut stream = parser().stream(NonZeroUsize::MIN);
        let mut actual = Vec::new();
        while let Some(item) = stream.recv().await {
            actual.push(item.map_err(|error| match error {
                AsyncError::Parse(error) => error,
                other => panic!("{other}"),
            }));
        }
        assert_eq!(actual, expected);
        let Err(AsyncError::Parse(first)) = parser().parse().await else {
            panic!("batch parsing should return the first error");
        };
        assert_eq!(Err(first), expected[0]);
    }

    #[tokio::test]
    async fn dropping_full_stream_releases_producer() {
        let log = write_log(
            [record(1.0), record(2.0), record(3.0)]
                .join("\n")
                .as_bytes(),
        );
        let mut logs = AsyncLogParser::new(log.path()).stream(NonZeroUsize::MIN);
        assert_eq!(logs.recv().await.unwrap().unwrap().exectime, 1.0);
        let worker = logs.worker.take().unwrap();
        // 容量为一，剩余两条结果需要消费端腾出空间才能全部入队。
        assert!(!worker.is_finished());
        drop(logs);
        worker.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn stream_reports_worker_panic_after_queued_records() {
        let (sender, receiver) = mpsc::channel(1);
        let worker = tokio::task::spawn_blocking(move || {
            sender.blocking_send(Ok(Sqllog::default())).unwrap();
            panic!("test stream worker");
        });
        let mut logs = AsyncLogStream {
            receiver,
            worker: Some(worker),
        };
        assert!(matches!(logs.recv().await, Some(Ok(_))));
        assert!(matches!(
            logs.recv().await,
            Some(Err(AsyncError::Panic(message))) if message.contains("test stream worker")
        ));
        assert!(logs.recv().await.is_none());
    }
}
