//! 只负责按原始字节切分记录。读到下一条记录头时保留它，交给下次读取。

use std::io::{self, BufRead, Read};

use memchr::memchr;

use super::LARGE_RECORD_BYTES;
use super::header::{Header, TIMESTAMP_LEN, has_metadata_prefix, is_timestamp_start};

// 足以容纳时间戳、常规元数据首字段及分隔符。跨缓冲区时最多预读这么多字节。
pub(super) const PREFIX_LEN: usize = TIMESTAMP_LEN + 32;

pub(super) enum Frame {
    End,
    Record { line_number: u64 },
    TooLarge { line_number: u64, max_bytes: usize },
}

pub(super) struct FrameReader<R> {
    reader: R,
    prefix: Vec<u8>,
    line: u64,
    finished: bool,
    max_bytes: usize,
}

impl<R: BufRead> FrameReader<R> {
    pub(super) fn new(reader: R, max_bytes: usize) -> Self {
        Self {
            reader,
            prefix: Vec::new(),
            line: 1,
            finished: false,
            max_bytes,
        }
    }

    pub(super) fn read(&mut self, bytes: &mut Vec<u8>) -> io::Result<Frame> {
        if self.finished {
            return Ok(Frame::End);
        }
        bytes.clear();
        let result = self.read_frame(bytes);
        if result.is_err() {
            self.finished = true;
        }
        result
    }

    fn read_frame(&mut self, bytes: &mut Vec<u8>) -> io::Result<Frame> {
        let mut line_number = self.line;
        let mut at_line_start = true;
        let mut record = RecordState::Reading {
            sql: SqlState::Text,
            scanned: 0,
        };

        loop {
            let buffered = !self.prefix.is_empty();
            let buf = if buffered {
                self.prefix.as_slice()
            } else {
                let buf = match self.reader.fill_buf() {
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    result => result?,
                };
                if buf.is_empty() {
                    self.finished = true;
                    break;
                }
                if at_line_start && buf.len() < PREFIX_LEN && !buf.contains(&b'\n') {
                    (&mut self.reader)
                        .take(PREFIX_LEN as u64)
                        .read_until(b'\n', &mut self.prefix)?;
                    continue;
                }
                buf
            };

            // 只预览前缀，下一条记录的首段仍由下一次读取处理。
            if at_line_start
                && record.ends_before(bytes, &buf[..buf.len().min(PREFIX_LEN)], self.max_bytes)
            {
                break;
            }
            let consumed = memchr(b'\n', buf).map_or(buf.len(), |i| i + 1);
            let chunk = &buf[..consumed];
            let chunk = if self.line == 1 && at_line_start {
                chunk.strip_prefix(b"\xef\xbb\xbf").unwrap_or(chunk)
            } else {
                chunk
            };

            let newline = chunk.ends_with(b"\n");
            self.line += u64::from(newline);
            if at_line_start && record.is_empty(bytes) && matches!(chunk, b"\n" | b"\r\n") {
                line_number = self.line;
            } else {
                record.append(bytes, chunk, self.max_bytes);
            }
            at_line_start = newline;
            if buffered {
                self.prefix.clear();
            } else {
                self.reader.consume(consumed);
            }
        }

        Ok(record.finish(bytes, line_number, self.max_bytes))
    }
}

fn record_len(bytes: &[u8]) -> usize {
    bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes)
        .len()
}

// 超限后不再保存正文，也不再根据已经丢弃的 SQL 判断边界。
enum RecordState {
    Reading { sql: SqlState, scanned: usize },
    Discarding,
}

impl RecordState {
    fn is_empty(&self, bytes: &[u8]) -> bool {
        bytes.is_empty() && matches!(self, Self::Reading { .. })
    }

    fn ends_before(&mut self, bytes: &[u8], line: &[u8], max_bytes: usize) -> bool {
        if self.is_empty(bytes) || !is_timestamp_start(line) {
            return false;
        }
        // 超限后任何时间戳都能恢复边界，确保下一条坏记录仍可独立报错。
        let Self::Reading { sql, scanned } = self else {
            return true;
        };
        if has_metadata_prefix(line) || record_len(bytes) > max_bytes {
            return true;
        }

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
        bytes.truncate(record_len(bytes));
        if matches!(self, Self::Discarding) || bytes.len() > max_bytes {
            Frame::TooLarge {
                line_number,
                max_bytes,
            }
        } else if bytes.is_empty() {
            Frame::End
        } else {
            Frame::Record { line_number }
        }
    }
}

// 及时释放已丢弃的超限记录和转码后遗留的大缓冲区。
pub(super) fn clear_record(bytes: &mut Vec<u8>) {
    if bytes.capacity() >= LARGE_RECORD_BYTES {
        *bytes = Vec::new();
    } else {
        bytes.clear();
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufReader;

    // 每次实际读取前都插入一次 Interrupted，包含跨分块拼接前缀期间的读取。
    struct Interrupted<'a> {
        input: &'a [u8],
        interrupt: bool,
    }

    impl Read for Interrupted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.interrupt = !self.interrupt;
            if self.interrupt {
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.input.read(buf)
        }
    }

    const TS: &str = "2025-08-12 10:57:09.548";

    #[test]
    fn chunk_size_does_not_change_boundaries_or_interior_newlines() {
        let first = format!(
            "{TS} (user:u) SELECT 'a''b\r\n{TS} middle' -- 'ignored\n/* comment\n{TS} text */\nFROM t"
        );
        let last = format!("{TS} (appname:client) ok");
        let input = format!("\u{feff}\r\n\n{first}\r\n{TS} bad\n{last}");
        for capacity in 1..=input.len() {
            let source = Interrupted {
                input: input.as_bytes(),
                interrupt: false,
            };
            let mut frames =
                FrameReader::new(BufReader::with_capacity(capacity, source), first.len());
            let mut bytes = Vec::new();
            for (line, expected) in [(3, first.as_str()), (8, &format!("{TS} bad")), (9, &last)] {
                assert!(
                    matches!(frames.read(&mut bytes).unwrap(), Frame::Record {line_number} if line == line_number),
                    "capacity={capacity}, line={line}"
                );
                assert_eq!(bytes, expected.as_bytes(), "capacity={capacity}");
            }
            assert!(matches!(frames.read(&mut bytes).unwrap(), Frame::End));
        }
    }

    #[test]
    fn recovering_from_oversized_input_is_independent_of_crlf_allowance() {
        let first = format!("{TS} (user:u) SELECT 'unfinished");
        for padding in ["", "more text"] {
            for ending in ["\n", "\r\n"] {
                let input = format!("{first}{padding}{ending}{TS} bad\n{TS} () ok");
                let mut frames = FrameReader::new(input.as_bytes(), first.len() - 1);
                let mut bytes = Vec::new();
                assert!(matches!(
                    frames.read(&mut bytes).unwrap(),
                    Frame::TooLarge { line_number: 1, .. }
                ));
                assert!(matches!(
                    frames.read(&mut bytes).unwrap(),
                    Frame::Record { line_number: 2 }
                ));
                assert_eq!(bytes, format!("{TS} bad").as_bytes());
                assert!(matches!(
                    frames.read(&mut bytes).unwrap(),
                    Frame::Record { line_number: 3 }
                ));
            }
        }
    }
}
