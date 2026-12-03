use dm_database_parser_sqllog::{IoOperation, ParseError};
use std::{io, path::Path, process::ExitCode};

pub fn run(task: impl FnOnce() -> Result<(), ParseError>) -> ExitCode {
    env_logger::Builder::new()
        .filter_level(log::LevelFilter::Error)
        .init();
    match task() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // I/O failures were logged at the failing operation.
            if !matches!(err, ParseError::IoError(_)) {
                eprintln!("{err}");
            }
            ExitCode::FAILURE
        }
    }
}

pub fn stdout_error(error: io::Error) -> ParseError {
    IoOperation::Write.report(Path::new("stdout"), error)
}
