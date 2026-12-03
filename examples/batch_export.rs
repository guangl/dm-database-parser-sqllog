//! batch_export -- 将 SQL 日志导出为 CSV 格式到 stdout

mod common;

use dm_database_parser_sqllog::{IoOperation, ParseError};
use std::env;
use std::io::{self, Write};
use std::path::Path;

fn main() -> std::process::ExitCode {
    common::run(run)
}

fn run() -> Result<(), ParseError> {
    let path = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("Error: missing required file path argument");
        eprintln!("Usage: batch_export <path-to-sqllog>");
        std::process::exit(1);
    });

    let records = dm_database_parser_sqllog::records(path)?;

    let mut output = io::BufWriter::new(io::stdout().lock());
    writeln!(output, "timestamp,username,sql,exec_time,exec_time_unit")
        .map_err(common::stdout_error)?;

    for result in records {
        let record = result?;
        write!(
            output,
            "{},{},{},",
            csv_quote(&record.ts),
            csv_quote(&record.username),
            csv_quote(&record.sql),
        )
        .map_err(common::stdout_error)?;
        match record.source_exectime {
            Some(time) => {
                let (value, unit) = time.into_parts();
                writeln!(output, "{value},{unit}").map_err(common::stdout_error)?;
            }
            None => writeln!(output, ",").map_err(common::stdout_error)?,
        }
    }
    output
        .flush()
        .map_err(|e| IoOperation::Flush.report(Path::new("stdout"), e))?;
    Ok(())
}

fn csv_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
