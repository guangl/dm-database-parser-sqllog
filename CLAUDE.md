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

The library reads DM SQL logs with a buffered file iterator. Each item is a fully decoded, owned `Sqllog` or a `ParseError` with the failing record's starting line for format errors.

- `src/parser/builder.rs` and `encoding.rs` handle file setup and UTF-8/GB18030 decoding. With no hint, the builder samples up to 64 KiB at the head and 4 KiB at the tail. An explicit `FileEncodingHint::Auto` selects decoding per field.
- `records(path)` samples and iterates the same open file. A reusable `LogParser` stores the path and encoding, and each `iter()` opens the current file at that path.
- `src/parser/iterator.rs` groups physical lines into records, preserves embedded newlines and tracks starting line numbers.
- `src/parser/decode.rs` reads the header, tag and metadata. `indicators.rs` separates the SQL body from trailing execution metrics and preserves the logged duration and unit. Public record types live in `src/record.rs`.
- `src/filter/` implements predicates and iterator adapters. `apply_filter_keep_errors` passes through errors. The shortcut filters and `apply_filter` skip them.
- `src/async_api/` runs the synchronous parser on a Tokio blocking thread and collects the results. Parse and I/O errors propagate through `AsyncError`.

### Performance Notes

- Throughput target: >4 million records/sec (>1 GB/s) single-threaded
- Benchmark baseline is tracked in `benchmarks/baseline.json`
