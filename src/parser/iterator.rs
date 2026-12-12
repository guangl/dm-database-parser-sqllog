use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::PathBuf;

use memchr::memchr;

use super::{
    decode::{LARGE_RECORD_BYTES, parse_record_with_hint},
    encoding::Decoding,
    header::{Header, has_metadata_prefix, is_timestamp_start, timestamp_shape},
    sql::SqlState,
};
use crate::{IoOperation, ParseError, Sqllog};

/// SQL 日志记录的流式迭代器。
pub struct LogIterator {
    reader: BufReader<File>,
    path: PathBuf,
    record: RecordBuffer,
    // 当时间戳横跨两个 I/O 缓冲区时，暂存时间戳及元数据起始标记。
    prefix: Vec<u8>,
    done: bool,
}

struct RecordBuffer {
    encoding: Decoding,
    bytes: Vec<u8>,
    max_bytes: usize,
    oversized: bool,
    start_line: u64,
    current_line: u64,
    at_line_start: bool,
    sql_state: SqlState,
    scanned: usize,
}

impl RecordBuffer {
    fn record_len(&self) -> usize {
        self.bytes
            .strip_suffix(b"\r\n")
            .or_else(|| self.bytes.strip_suffix(b"\n"))
            .unwrap_or(&self.bytes)
            .len()
    }

    fn starts_record(&mut self, chunk: &[u8]) -> bool {
        if !timestamp_shape(chunk) {
            return false;
        }
        // 无论读缓冲区在哪里断开，始终用相同长度的候选行首做恢复判断。
        let prefix = &chunk[..chunk.len().min(HEADER_PREFIX_LEN)];
        let truncated = prefix.len() == HEADER_PREFIX_LEN && !prefix.ends_with(b"\n");
        // 包含 LF 的缓冲区可能刚好比上限多两字节，尚未触发 push 中的丢弃。
        if self.oversized || self.record_len() > self.max_bytes {
            return has_metadata_prefix(prefix)
                && (Header::parse(prefix).is_some() || (truncated && is_timestamp_start(prefix)));
        }
        let valid = is_timestamp_start(prefix);
        if !valid && !has_metadata_prefix(prefix) {
            return false;
        }
        let unscanned = if self.scanned == 0 {
            let Some(header) = Header::parse(&self.bytes) else {
                return true;
            };
            header.content
        } else {
            &self.bytes[self.scanned..]
        };
        self.sql_state.scan(unscanned);
        self.scanned = self.bytes.len();
        if self.sql_state == SqlState::Text {
            return true;
        }
        // 字符串或注释里也会出现时间戳和指标，恢复必须有下一条记录的证据。
        if !valid || !has_metadata_prefix(prefix) {
            return false;
        }
        let Some(next) = Header::parse(prefix) else {
            return truncated;
        };
        // 不能用截断的 SQL 前缀判断引号是否配对。
        if !truncated && self.sql_state.closes_on(next.content) {
            return false;
        }
        next.looks_like_record() || super::indicators::split(unscanned).0.len() < unscanned.len()
    }

    // chunk 从物理行开头或上个分块末尾开始，最多包含一个末尾换行。
    fn push(&mut self, chunk: &[u8]) -> Option<Result<Sqllog, ParseError>> {
        // BOM 是文件前缀，不属于第一条记录，也不计入记录上限。
        let chunk = if self.current_line == 1 && self.at_line_start {
            chunk.strip_prefix(b"\xef\xbb\xbf").unwrap_or(chunk)
        } else {
            chunk
        };
        let mut previous = None;
        if self.at_line_start && self.starts_record(chunk) {
            previous = self.finish();
            self.start_line = self.current_line;
        }

        if !self.oversized {
            // 末尾可能是 CRLF。等到确定记录结束时再扣除分隔符。
            let remaining = self.max_bytes.saturating_add(2) - self.bytes.len();
            if chunk.len() <= remaining {
                self.bytes.extend_from_slice(chunk);
            } else {
                self.oversized = true;
                self.clear_bytes();
            }
        }
        self.at_line_start = chunk.ends_with(b"\n");
        self.current_line += u64::from(self.at_line_start);
        previous
    }

    fn finish(&mut self) -> Option<Result<Sqllog, ParseError>> {
        let record_len = self.record_len();
        self.bytes.truncate(record_len);
        let result = if self.oversized || record_len > self.max_bytes {
            Some(Err(ParseError::RecordTooLarge {
                line_number: self.start_line,
                max_bytes: self.max_bytes,
            }))
        } else if record_len == 0 {
            None
        } else {
            let encoding = self.encoding.for_record(&self.bytes);
            Some(parse_record_with_hint(
                &mut self.bytes,
                encoding,
                self.start_line,
            ))
        };
        self.clear_bytes();
        self.oversized = false;
        self.scanned = 0;
        self.sql_state = SqlState::Text;
        result
    }

    fn clear_bytes(&mut self) {
        // 释放超限、转码或大元数据留下的缓冲区，供后面的短记录重新按需分配。
        if self.bytes.len() >= LARGE_RECORD_BYTES {
            self.bytes = Vec::new();
        } else {
            self.bytes.clear();
        }
    }
}

// 行首跨读取缓冲区时只预读有限字节，不缓存整条超限记录。
const HEADER_PREFIX_LEN: usize = 512;

impl LogIterator {
    pub(super) fn new(file: File, path: PathBuf, encoding: Decoding, max_bytes: usize) -> Self {
        Self {
            reader: BufReader::with_capacity(64 * 1024, file),
            path,
            record: RecordBuffer {
                encoding,
                bytes: Vec::new(),
                max_bytes,
                oversized: false,
                start_line: 1,
                current_line: 1,
                at_line_start: true,
                scanned: 0,
                sql_state: SqlState::Text,
            },
            prefix: Vec::new(),
            done: false,
        }
    }

    fn read_record(&mut self) -> io::Result<Option<Result<Sqllog, ParseError>>> {
        loop {
            let buf = self.reader.fill_buf()?;
            if buf.is_empty() {
                self.done = true;
                return Ok(self.record.finish());
            }

            let end = memchr(b'\n', buf);
            let previous =
                if self.record.at_line_start && buf.len() < HEADER_PREFIX_LEN && end.is_none() {
                    self.prefix.clear();
                    (&mut self.reader)
                        .take(HEADER_PREFIX_LEN as u64)
                        .read_until(b'\n', &mut self.prefix)?;
                    self.record.push(&self.prefix)
                } else {
                    let len = end.map_or(buf.len(), |i| i + 1);
                    let previous = self.record.push(&buf[..len]);
                    self.reader.consume(len);
                    previous
                };
            if previous.is_some() {
                return Ok(previous);
            }
        }
    }
}

impl Iterator for LogIterator {
    type Item = Result<Sqllog, ParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.done {
            match self.read_record() {
                Ok(result) => return result,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    self.done = true;
                    return Some(Err(IoOperation::Read.report(&self.path, error)));
                }
            }
        }
        None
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
