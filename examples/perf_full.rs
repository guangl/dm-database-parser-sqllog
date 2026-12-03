/// Benchmark comparing iter() performance on a synthetic 50MB log file.
mod common;

use dm_database_parser_sqllog::{IoOperation, LogParserBuilder, ParseError};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

const TARGET_SIZE: usize = 50 * 1024 * 1024;
const WARMUP_ITERS: usize = 3;
const BENCH_ITERS: usize = 20;

static RECORD_TEMPLATE: &[u8] = b"2025-08-12 10:57:09.548 (EP[0] sess:0x178ebca0 thrd:757455 user:HBTCOMS_V3_PROD trxid:0 stmt:0x285eb060 appname:myapp ip:::ffff:10.3.100.68) [SEL] SELECT id, name, value FROM some_table WHERE condition = 1 EXECTIME: 0(ms) ROWCOUNT: 1(rows) EXEC_ID: 289655178.\n";

fn generate_log_data(target_bytes: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(target_bytes + RECORD_TEMPLATE.len());
    while data.len() < target_bytes {
        data.extend_from_slice(RECORD_TEMPLATE);
    }
    data
}

fn bench_iter(path: &Path) -> Result<Vec<Duration>, ParseError> {
    let mut durations = Vec::with_capacity(BENCH_ITERS);
    for _ in 0..BENCH_ITERS {
        let parser = LogParserBuilder::new(path).build()?;
        let start = Instant::now();
        let count: usize = parser
            .iter()?
            .try_fold(0, |count, record| record.map(|_| count + 1))?;
        let elapsed = start.elapsed();
        durations.push(elapsed);
        std::hint::black_box(count);
    }
    Ok(durations)
}

fn throughput_mb_s(bytes: usize, duration: Duration) -> f64 {
    bytes as f64 / 1024.0 / 1024.0 / duration.as_secs_f64()
}

fn report(label: &str, durations: &[Duration], file_bytes: usize) -> Result<(), ParseError> {
    let mut throughputs: Vec<f64> = durations
        .iter()
        .map(|d| throughput_mb_s(file_bytes, *d))
        .collect();
    throughputs.sort_by(|a, b| a.partial_cmp(b).unwrap());

    let min = throughputs.first().copied().unwrap_or(0.0);
    let max = throughputs.last().copied().unwrap_or(0.0);
    let avg = throughputs.iter().sum::<f64>() / throughputs.len() as f64;
    let median = if throughputs.len().is_multiple_of(2) {
        (throughputs[throughputs.len() / 2 - 1] + throughputs[throughputs.len() / 2]) / 2.0
    } else {
        throughputs[throughputs.len() / 2]
    };

    writeln!(io::stdout().lock(),
        "{label:<12} min={min:>8.1} MB/s  median={median:>8.1} MB/s  avg={avg:>8.1} MB/s  max={max:>8.1} MB/s"
    ).map_err(common::stdout_error)
}

fn main() -> std::process::ExitCode {
    common::run(run)
}

fn run() -> Result<(), ParseError> {
    writeln!(
        io::stdout().lock(),
        "Generating ~{} MB synthetic log data…",
        TARGET_SIZE / 1024 / 1024
    )
    .map_err(common::stdout_error)?;
    let data = generate_log_data(TARGET_SIZE);
    let actual_bytes = data.len();
    writeln!(
        io::stdout().lock(),
        "Generated {:.2} MB ({} records)",
        actual_bytes as f64 / 1024.0 / 1024.0,
        actual_bytes / RECORD_TEMPLATE.len()
    )
    .map_err(common::stdout_error)?;

    let mut tmp = tempfile::NamedTempFile::new()
        .map_err(|e| IoOperation::Write.report(&std::env::temp_dir(), e))?;
    tmp.write_all(&data)
        .map_err(|e| IoOperation::Write.report(tmp.path(), e))?;
    drop(data);

    writeln!(
        io::stdout().lock(),
        "\nWarm-up ({WARMUP_ITERS} iterations)…"
    )
    .map_err(common::stdout_error)?;
    for _ in 0..WARMUP_ITERS {
        let parser = LogParserBuilder::new(tmp.path()).build()?;
        parser.iter()?.try_for_each(|record| record.map(|_| ()))?;
    }

    writeln!(
        io::stdout().lock(),
        "\nBenchmarking ({BENCH_ITERS} iterations)…\n"
    )
    .map_err(common::stdout_error)?;

    let iter_durations = bench_iter(tmp.path())?;

    writeln!(io::stdout().lock(), "Results ({actual_bytes} bytes):")
        .map_err(common::stdout_error)?;
    report("iter()", &iter_durations, actual_bytes)
}
