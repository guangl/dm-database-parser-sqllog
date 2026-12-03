//! filter_slow_queries -- 过滤执行时间 >= 100ms 的慢查询

mod common;

use dm_database_parser_sqllog::{FilterBuilder, ParseError};
use std::env;
use std::io::{self, Write};

fn main() -> std::process::ExitCode {
    common::run(run)
}

fn run() -> Result<(), ParseError> {
    let path = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("Error: missing required file path argument");
        eprintln!("Usage: filter_slow_queries <path-to-sqllog>");
        std::process::exit(1);
    });

    let parser = dm_database_parser_sqllog::LogParserBuilder::new(&path).build()?;

    let filter = FilterBuilder::new().exec_time_gte(100.0).build();
    let mut output = io::stdout().lock();
    for result in parser.iter()?.apply_filter_keep_errors(filter) {
        let record = match result {
            Err(ParseError::InvalidFormat { .. }) => continue,
            other => other?,
        };
        writeln!(
            output,
            "{} | {}ms | {}",
            record.ts, record.exectime, record.sql
        )
        .map_err(common::stdout_error)?;
    }

    Ok(())
}
