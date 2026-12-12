use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::PathBuf;

use memchr::{memchr, memchr3};

use super::{
    FileEncodingHint,
    decode::{Header, LARGE_RECORD_BYTES, parse_record_with_hint},
};
use crate::{IoOperation, ParseError, Sqllog};

/// 记录起始行按时间戳前缀及固定分隔符识别。
#[inline]
fn is_timestamp_start(line: &[u8]) -> bool {
    line.len() >= TIMESTAMP_LEN
        && line.starts_with(b"20")
        && line[4] == b'-'
        && line[7] == b'-'
        && line[10] == b' '
        && line[13] == b':'
        && line[16] == b':'
        && line[19] == b'.'
}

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
    encoding: FileEncodingHint,
    bytes: Vec<u8>,
    max_bytes: usize,
    oversized: bool,
    start_line: u64,
    current_line: u64,
    at_line_start: bool,
    sql_state: SqlState,
    scanned: usize,
}

// 遇到候选记录头时，增量检查前文是否仍在跨行 SQL 中。
#[derive(Clone, Copy, Default, PartialEq)]
enum SqlState {
    #[default]
    Text,
    Quoted(u8),
    BlockComment,
}

impl SqlState {
    // 输入总是完整物理行，因此转义引号和注释标记不会被分块拆开。
    fn scan(&mut self, bytes: &[u8]) {
        // 没有引号或块注释起点时，行注释也不会改变下一行的状态。
        if *self == Self::Text && memchr3(b'\'', b'"', b'/', bytes).is_none() {
            return;
        }
        let mut chars = bytes.iter().copied().peekable();
        while let Some(ch) = chars.next() {
            match (*self, ch) {
                (Self::Text, b'\'' | b'"') => *self = Self::Quoted(ch),
                (Self::Text, b'-') if chars.next_if_eq(&b'-').is_some() => {
                    chars.by_ref().find(|&c| c == b'\n');
                }
                (Self::Text, b'/') if chars.next_if_eq(&b'*').is_some() => {
                    *self = Self::BlockComment
                }
                (Self::BlockComment, b'*') if chars.next_if_eq(&b'/').is_some() => {
                    *self = Self::Text
                }
                (Self::Quoted(quote), _) if ch == quote && chars.next_if_eq(&ch).is_none() => {
                    *self = Self::Text
                }
                _ => {}
            }
        }
    }
}

impl RecordBuffer {
    fn starts_record(&mut self, chunk: &[u8]) -> bool {
        if !is_timestamp_start(chunk) {
            return false;
        }
        if self.oversized {
            // 正文已丢弃，只检查元数据左括号，不限定字段顺序或括号内空格。
            let suffix =
                chunk[TIMESTAMP_LEN..chunk.len().min(HEADER_PREFIX_LEN)].trim_ascii_start();
            return suffix.starts_with(b"(")
                || (suffix.is_empty() && chunk.len() >= HEADER_PREFIX_LEN);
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
        // 失败或截断的 SQL 可能缺少闭合引号。完整指标尾段仍可标识记录结束。
        self.sql_state == SqlState::Text || super::indicators::split(unscanned).1.complete
    }

    // chunk 从物理行开头或上个分块末尾开始，最多包含一个末尾换行。
    fn push(&mut self, chunk: &[u8]) -> Option<Result<Sqllog, ParseError>> {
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
        let record_len = self
            .bytes
            .strip_suffix(b"\r\n")
            .or_else(|| self.bytes.strip_suffix(b"\n"))
            .unwrap_or(&self.bytes)
            .len();
        self.bytes.truncate(record_len);
        let result = if self.oversized || record_len > self.max_bytes {
            Some(Err(ParseError::RecordTooLarge {
                line_number: self.start_line,
                max_bytes: self.max_bytes,
            }))
        } else if record_len == 0 {
            None
        } else {
            Some(parse_record_with_hint(
                &mut self.bytes,
                self.encoding,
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

const TIMESTAMP_LEN: usize = 23;
// 超限恢复时需要看到时间戳后的空格和左括号。
const HEADER_PREFIX_LEN: usize = TIMESTAMP_LEN + b" (".len();

impl LogIterator {
    pub(super) fn new(
        file: File,
        path: PathBuf,
        encoding: FileEncodingHint,
        max_bytes: usize,
    ) -> Self {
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
