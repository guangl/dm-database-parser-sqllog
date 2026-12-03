use dm_database_parser_sqllog::{IoOperation, ParseError, records};
use std::{io, path::Path, sync::Mutex};

struct Capture(Mutex<Vec<String>>);

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        assert_eq!(record.level(), log::Level::Error);
        assert_eq!(record.target(), "dm_database_parser_sqllog::io");
        self.0.lock().unwrap().push(record.args().to_string());
    }

    fn flush(&self) {}
}

#[test]
fn logs_the_same_diagnostic_once_per_failure() {
    static LOGS: Capture = Capture(Mutex::new(Vec::new()));
    log::set_logger(&LOGS).unwrap();
    log::set_max_level(log::LevelFilter::Error);
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.log");
    let error = records(&missing).err().expect("missing input");
    assert!(matches!(error, ParseError::IoError(_)));
    let message = error.to_string();
    assert!(message.contains("SQLLOG-IO-001"));
    assert!(message.contains("missing.log"));
    assert!(message.contains("os error"));
    let mut expected = vec![message];

    for (operation, kind, code) in [
        (IoOperation::Read, io::ErrorKind::Other, "SQLLOG-IO-002"),
        (
            IoOperation::Seek,
            io::ErrorKind::NotSeekable,
            "SQLLOG-IO-003",
        ),
        (
            IoOperation::Write,
            io::ErrorKind::StorageFull,
            "SQLLOG-IO-004",
        ),
        (
            IoOperation::Flush,
            io::ErrorKind::BrokenPipe,
            "SQLLOG-IO-005",
        ),
    ] {
        let error = operation.report(Path::new("target"), kind.into());
        let message = error.to_string();
        assert!(message.contains(code));
        assert!(message.contains("target"));
        if kind == io::ErrorKind::StorageFull {
            assert!(message.contains("空间"));
        }
        expected.push(message);
    }
    assert_eq!(*LOGS.0.lock().unwrap(), expected);
}
