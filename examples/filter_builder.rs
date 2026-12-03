//! filter_builder — FilterBuilder 链式构造组合过滤器演示
//!
//! 用法：`cargo run --example filter_builder <path-to-sqllog>`

use dm_database_parser_sqllog::{FilterBuilder, LogParserBuilder};
mod common;

use dm_database_parser_sqllog::ParseError;
use std::env;
use std::io::{self, Write};

fn main() -> std::process::ExitCode {
    common::run(run)
}

fn run() -> Result<(), ParseError> {
    let path = env::args().nth(1).unwrap_or_else(|| {
        eprintln!("Usage: filter_builder <path-to-sqllog>");
        std::process::exit(1);
    });

    // 多字段 AND 组合：exec_time > 1ms AND sql 含 "SELECT"
    let filter = FilterBuilder::new()
        .exec_time_gt(1.0)
        .sql_contains("SELECT")
        .build();

    let parser = LogParserBuilder::new(&path).build()?;
    let mut count = 0usize;

    let mut output = io::stdout().lock();
    for result in parser.iter()?.apply_filter_keep_errors(filter) {
        let record = match result {
            Err(ParseError::InvalidFormat { .. }) => continue,
            other => other?,
        };
        writeln!(
            output,
            "{} | ep={} | {}ms | {}",
            record.ts, record.ep, record.exectime, record.sql
        )
        .map_err(common::stdout_error)?;
        count += 1;
    }

    writeln!(output, "共匹配 {} 条记录", count).map_err(common::stdout_error)?;
    Ok(())
}
