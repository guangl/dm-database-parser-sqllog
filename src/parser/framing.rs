//! 按原始字节划分记录。只有行首可能是记录边界，SQL 词法状态按需推进。

use std::io::{self, BufRead, BufReader, Read};

use memchr::memchr;

use super::LARGE_RECORD_BYTES;
use super::header::{self, HEADER_PREFIX_LEN, Header};

// 仅在时间戳后缺少常规元数据起始标记时，检查前文是否仍在跨行 SQL 中。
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

// 超限后不再保存正文，也不再根据已经丢弃的 SQL 判断边界。
enum RecordState {
    Reading { sql: SqlState, scanned: usize },
    Discarding,
}

impl RecordState {
    fn ends_before(&mut self, bytes: &[u8], line: &[u8]) -> bool {
        if bytes.is_empty() && matches!(self, Self::Reading { .. }) {
            return false;
        }
        if !header::is_timestamp_start(line) {
            return false;
        }
        if header::has_metadata_prefix(line) {
            return true;
        }
        let Self::Reading { sql, scanned } = self else {
            return false;
        };

        // 只有含糊的时间戳才需要扫描 SQL，且每个字节最多扫描一次。
        let unscanned = if *scanned == 0 {
            let Some(header) = Header::parse(bytes) else {
                return true;
            };
            header.content
        } else {
            &bytes[*scanned..]
        };
        sql.scan(unscanned);
        *scanned = bytes.len();
        *sql == SqlState::Text
    }

    fn append(&mut self, bytes: &mut Vec<u8>, chunk: &[u8], max_bytes: usize) {
        if matches!(self, Self::Discarding) {
            return;
        }
        // 给末尾可能出现的 CRLF 留两个字节，内部换行照常计入上限。
        if chunk.len() <= max_bytes.saturating_add(2) - bytes.len() {
            bytes.extend_from_slice(chunk);
        } else {
            *self = Self::Discarding;
            clear_record(bytes);
        }
    }

    fn finish(self, bytes: &mut Vec<u8>, line_number: u64, max_bytes: usize) -> Frame {
        bytes.truncate(without_ending(bytes).len());
        if matches!(self, Self::Discarding) || bytes.len() > max_bytes {
            Frame::TooLarge {
                line_number,
                max_bytes,
            }
        } else if bytes.is_empty() {
            Frame::Eof
        } else {
            Frame::Record { line_number }
        }
    }
}

pub(super) enum Frame {
    Record { line_number: u64 },
    TooLarge { line_number: u64, max_bytes: usize },
    Eof,
}

pub(super) struct RecordReader<R> {
    input: BufReader<R>,
    // 跨缓冲区的行首最多预读一个前缀，命中边界时留到下一次读取。
    prefix: Vec<u8>,
    next_line: u64,
    finished: bool,
    max_bytes: usize,
}

impl<R: Read> RecordReader<R> {
    pub(super) fn new(input: BufReader<R>, max_bytes: usize) -> Self {
        Self {
            input,
            prefix: Vec::new(),
            next_line: 1,
            finished: false,
            max_bytes,
        }
    }

    // 预览当前行的一段，换行符只能位于末尾。只有行首被分块截断时才复制前缀。
    fn peek_chunk(&mut self, at_line_start: bool) -> io::Result<&[u8]> {
        if !self.prefix.is_empty() {
            return Ok(&self.prefix);
        }

        let buf = self.input.fill_buf()?;
        let end = memchr(b'\n', buf);
        if at_line_start && !buf.is_empty() && buf.len() < HEADER_PREFIX_LEN && end.is_none() {
            (&mut self.input)
                .take(HEADER_PREFIX_LEN as u64)
                .read_until(b'\n', &mut self.prefix)?;
            return Ok(&self.prefix);
        }
        let len = end.map_or(buf.len(), |i| i + 1);
        Ok(&self.input.buffer()[..len])
    }

    fn consume_chunk(&mut self, len: usize, ends_line: bool) {
        if self.prefix.is_empty() {
            self.input.consume(len);
        } else {
            self.prefix.clear();
        }
        self.next_line += u64::from(ends_line);
    }

    // 每次调用只拼一条记录。下一条记录的首段保留在输入缓冲区或 prefix 中。
    pub(super) fn read_into(&mut self, bytes: &mut Vec<u8>) -> io::Result<Frame> {
        if self.finished {
            return Ok(Frame::Eof);
        }
        debug_assert!(bytes.is_empty());
        let max_bytes = self.max_bytes;
        let mut line_number = self.next_line;
        let mut at_line_start = true;
        let mut record = RecordState::Reading {
            sql: SqlState::Text,
            scanned: 0,
        };

        loop {
            let current_line = self.next_line;
            let chunk = match self.peek_chunk(at_line_start) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Ok([]) => {
                    // 最后一条记录仍可交付，但此后不再读取追加到文件的内容。
                    self.finished = true;
                    break;
                }
                Err(error) => {
                    self.finished = true;
                    return Err(error);
                }
                Ok(chunk) => chunk,
            };
            if at_line_start && record.ends_before(bytes, chunk) {
                if !matches!(bytes.as_slice(), b"\n" | b"\r\n") {
                    break;
                }
                // 单个空行不构成记录。真正的起始行号从当前行算起。
                bytes.clear();
                line_number = current_line;
            }
            record.append(bytes, chunk, max_bytes);
            at_line_start = chunk.ends_with(b"\n");
            let len = chunk.len();
            self.consume_chunk(len, at_line_start);
        }

        Ok(record.finish(bytes, line_number, max_bytes))
    }
}

fn without_ending(bytes: &[u8]) -> &[u8] {
    bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes)
}

// 及时释放已丢弃的超限记录和转码后遗留的大缓冲区。
pub(super) fn clear_record(bytes: &mut Vec<u8>) {
    if bytes.capacity() >= LARGE_RECORD_BYTES {
        *bytes = Vec::new();
    } else {
        bytes.clear();
    }
}
