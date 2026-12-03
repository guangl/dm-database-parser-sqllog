use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use dm_database_parser_sqllog::{ParseError, records};
use std::hint::black_box;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Duration;
use tempfile::NamedTempFile;

const TARGET_BYTES: u64 = 5 * 1024 * 1024;
const SINGLE_LINE: &[u8] = b"2025-08-12 10:57:09.548 (EP[0] sess:0x178ebca0 thrd:757455 user:BENCHMARK trxid:0 stmt:0x285eb060 appname:bench) [SEL] SELECT id, name, value FROM benchmark_table WHERE id = 12345 EXECTIME: 1(ms) ROWCOUNT: 1(rows) EXEC_ID: 289655178.\n";
const MULTI_LINE: &[u8] = b"2025-08-12 10:57:09.548 (EP[0] sess:0x178ebca0 thrd:757455 user:BENCHMARK trxid:0 stmt:0x285eb060 appname:bench) [SEL] SELECT\n    t1.id,\n    t2.name\nFROM benchmark_table t1\nJOIN other_table t2 ON t1.id = t2.id\nWHERE t1.id = 12345 EXECTIME: 1(ms) ROWCOUNT: 1(rows) EXEC_ID: 289655178.\n";

struct Fixture {
    file: NamedTempFile,
    bytes: u64,
    records: u64,
}

fn fixture(pattern: &[&[u8]]) -> Fixture {
    let file = NamedTempFile::new().expect("create benchmark log");
    let mut writer = BufWriter::new(file.as_file());
    let mut bytes = 0;
    let mut records = 0;
    for record in pattern.iter().cycle() {
        writer.write_all(record).expect("write benchmark record");
        bytes += record.len() as u64;
        records += 1;
        if bytes >= TARGET_BYTES {
            break;
        }
    }
    writer.flush().expect("flush benchmark log");
    drop(writer);
    Fixture {
        file,
        bytes,
        records,
    }
}

fn count_records(path: &Path) -> Result<u64, ParseError> {
    records(path)?.try_fold(0, |count, record| {
        black_box(record?);
        Ok(count + 1)
    })
}

fn benchmark_parser(c: &mut Criterion) {
    let mut group = c.benchmark_group("parser_group");
    group.sample_size(30);
    group.measurement_time(Duration::from_secs(60));
    group.warm_up_time(Duration::from_secs(5));

    let real_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("sqllogs/dmsql_DSC0_20250812_092516.log");
    if real_path.exists() {
        group.bench_function("parse_sqllog_file_full", |b| {
            b.iter(|| black_box(count_records(&real_path).expect("parse real log")))
        });
    }

    for (name, data) in [
        ("parse_sqllog_file_5mb", fixture(&[SINGLE_LINE])),
        (
            "parse_sqllog_multiline_5mb",
            fixture(&[
                MULTI_LINE,
                SINGLE_LINE,
                SINGLE_LINE,
                SINGLE_LINE,
                SINGLE_LINE,
            ]),
        ),
    ] {
        let parse = || count_records(data.file.path()).expect("parse benchmark log");
        assert_eq!(parse(), data.records);
        group.throughput(Throughput::Bytes(data.bytes));
        group.bench_function(name, |b| b.iter(|| black_box(parse())));
        group.throughput(Throughput::Elements(data.records));
        group.bench_function(format!("{name}_rps"), |b| b.iter(|| black_box(parse())));
    }

    group.finish();
}

criterion_group!(benches, benchmark_parser);
criterion_main!(benches);
