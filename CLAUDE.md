# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
# Build
cargo build

# Test all
cargo test

# Run a single test
cargo test <test_name> -- --nocapture

# Run a specific test file
cargo test --test <file_name>   # e.g. --test parser_iterator

# Lint
cargo clippy

# Benchmarks
cargo bench --bench parser_benchmark
```

Coverage must remain ≥90% (`cargo llvm-cov --workspace --all-features --fail-under-lines 90`).

## Architecture

The library reads DM SQL logs with a buffered file iterator. Each item is a fully decoded, owned `Sqllog` or a `ParseError`. Format and record-size errors carry the record's starting line.

- `src/parser/builder.rs` and `encoding.rs` handle file setup and UTF-8/GB18030 decoding. With no hint, the builder samples up to 64 KiB at the head and 4 KiB at the tail. An explicit `FileEncodingHint::Auto` selects decoding per field.
- `records(path)` and `LogParserBuilder::records()` sample and iterate the same open file. A reusable `LogParser` stores the path and encoding, and each `iter()` opens the current file at that path.
- `src/parser/framing.rs` reads one raw record at a time. `RecordReader` tracks physical lines, looks ahead at split headers, and stops on EOF or terminal I/O errors. `RecordState` tracks SQL quoting and switches to discarding bytes when the record exceeds its limit.
- `src/parser/header.rs` defines the timestamp and metadata syntax shared by boundary detection and decoding. `indicators.rs` validates consecutive trailing metrics from right to left.
- `src/parser/iterator.rs` turns framing outcomes into public results. `decode.rs` decodes the tag, fields and SQL, transferring the input allocation to large UTF-8 SQL bodies when possible. Public record types live in `src/record.rs`.
- `src/filter/` implements predicates and iterator adapters. `apply_filter_keep_errors` and async parsing share `Filter::matches_or_error`. The shortcut filters and `apply_filter` skip errors.
- `src/async_api/` runs synchronous parsing on a Tokio blocking thread. It defaults to explicit `FileEncodingHint::Auto`. `parse()` stops at the first error. `stream(capacity)` delivers errors in order and checks for cancellation before reading each record, including records rejected by the filter.

### Performance Notes

- Throughput target: >4 million records/sec (>1 GB/s) single-threaded
- Benchmark baseline is tracked in `benchmarks/baseline.json`
