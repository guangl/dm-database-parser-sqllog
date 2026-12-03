use std::fs::File;
use std::io::{BufRead, BufReader};
use std::mem;
use std::path::{Path, PathBuf};

use super::{FileEncodingHint, decode::parse_record_with_hint};
use crate::{IoOperation, ParseError, Sqllog};

/// 记录起始行按时间戳前缀及固定分隔符识别。
#[inline]
fn is_timestamp_start(line: &[u8]) -> bool {
    line.len() >= 23
        && line.starts_with(b"20")
        && line[4] == b'-'
        && line[7] == b'-'
        && line[10] == b' '
        && line[13] == b':'
        && line[16] == b':'
        && line[19] == b'.'
}

/// SQL 日志记录的流式迭代器。
///
/// 内部使用 `BufReader` 逐行读取，内存峰值约等于单条最大记录的大小。
pub struct LogIterator {
    reader: BufReader<File>,
    path: PathBuf,
    encoding: FileEncodingHint,
    pending: Vec<u8>,
    pending_line_number: u64,
    lines_read: u64,
    line_buf: Vec<u8>,
    done: bool,
}

impl LogIterator {
    pub(super) fn new(file: File, path: PathBuf, encoding: FileEncodingHint) -> Self {
        Self {
            reader: BufReader::new(file),
            path,
            encoding,
            pending: Vec::new(),
            pending_line_number: 1,
            lines_read: 0,
            line_buf: Vec::new(),
            done: false,
        }
    }

    pub(super) fn open(path: &Path, encoding: FileEncodingHint) -> Result<Self, ParseError> {
        Ok(Self::new(
            super::open_input(path)?,
            path.to_owned(),
            encoding,
        ))
    }

    fn parse_pending(&self) -> Option<Result<Sqllog, ParseError>> {
        let record = self
            .pending
            .strip_suffix(b"\r\n")
            .or_else(|| self.pending.strip_suffix(b"\n"))
            .unwrap_or(&self.pending);
        if record.is_empty() {
            return None;
        }
        Some(parse_record_with_hint(
            record,
            self.encoding,
            self.pending_line_number,
        ))
    }
}

impl Iterator for LogIterator {
    type Item = Result<Sqllog, ParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        loop {
            self.line_buf.clear();
            match self.reader.read_until(b'\n', &mut self.line_buf) {
                Ok(0) => {
                    self.done = true;
                    return self.parse_pending();
                }
                Err(error) => {
                    self.done = true;
                    return Some(Err(IoOperation::Read.report(&self.path, error)));
                }
                Ok(_) => self.lines_read += 1,
            }

            if self.pending.is_empty() || is_timestamp_start(&self.line_buf) {
                let previous = self.parse_pending();
                mem::swap(&mut self.pending, &mut self.line_buf);
                self.pending_line_number = self.lines_read;
                if previous.is_some() {
                    return previous;
                }
            } else {
                self.pending.extend_from_slice(&self.line_buf);
            }
        }
    }
}

// ── 测试 ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_timestamp_start_valid() {
        let ts = b"2025-11-17 16:09:41.123";
        assert!(is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_wrong_year_prefix() {
        let ts = b"1025-11-17 16:09:41.123";
        assert!(!is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_wrong_month_separator() {
        let ts = b"2025X11-17 16:09:41.123";
        assert!(!is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_wrong_second_separator() {
        let ts = b"2025-11-17 16:09X41.123";
        assert!(!is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_wrong_millis_separator() {
        let ts = b"2025-11-17 16:09:41X123";
        assert!(!is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_exactly_23_bytes() {
        let ts = b"2025-11-17 16:09:41.123";
        assert_eq!(ts.len(), 23);
        assert!(is_timestamp_start(ts));
    }

    #[test]
    fn test_is_timestamp_start_trailing_garbage() {
        let ts = b"2025-11-17 16:09:41.123extra_garbage_here";
        assert!(is_timestamp_start(ts));
    }
}
