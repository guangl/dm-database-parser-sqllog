//! 只负责按原始字节切分记录。读到下一条记录头时保留它，交给下次读取。

use std::io::{self, BufRead, Read};

use memchr::memchr;

use super::header::{Header, TIMESTAMP_LEN, has_metadata_prefix, is_timestamp_start};

// 足以容纳时间戳、常规元数据首字段及分隔符。跨缓冲区时最多预读这么多字节。
const PREFIX_LEN: usize = TIMESTAMP_LEN + 32;

pub(super) enum Frame {
    End,
    Record { line_number: u64 },
    TooLarge { line_number: u64, max_bytes: usize },
}

pub(super) struct FrameReader<R> {
    reader: R,
    prefix: Vec<u8>,
    line: u64,
    max_bytes: usize,
}

impl<R: BufRead> FrameReader<R> {
    pub(super) fn new(reader: R, max_bytes: usize) -> Self {
        Self {
            reader,
            prefix: Vec::new(),
            line: 1,
            max_bytes,
        }
    }

    pub(super) fn read(&mut self, bytes: &mut Vec<u8>) -> io::Result<Frame> {
        bytes.clear();
        let mut line_number = self.line;
        let mut at_line_start = true;
        let mut oversized = false;
        let mut sql = SqlContext::default();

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

            // 边界判断只需看行首，不预先遍历下一条记录。
            if at_line_start && (oversized || !bytes.is_empty()) {
                let prefix = &buf[..buf.len().min(PREFIX_LEN)];
                if is_timestamp_start(prefix)
                    && (oversized
                        || has_metadata_prefix(prefix)
                        || record_len(bytes) > self.max_bytes
                        || !sql.is_open(bytes))
                {
                    break;
                }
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
            if !oversized {
                if at_line_start && bytes.is_empty() && matches!(chunk, b"\n" | b"\r\n") {
                    line_number = self.line;
                } else if chunk.len() <= self.max_bytes.saturating_add(2) - bytes.len() {
                    // 预留 CRLF，确定边界后才知道换行是否属于 SQL。
                    bytes.extend_from_slice(chunk);
                } else {
                    oversized = true;
                    bytes.clear();
                }
            }
            at_line_start = newline;
            if buffered {
                self.prefix.clear();
            } else {
                self.reader.consume(consumed);
            }
        }

        let len = record_len(bytes);
        bytes.truncate(len);
        Ok(if oversized || len > self.max_bytes {
            Frame::TooLarge {
                line_number,
                max_bytes: self.max_bytes,
            }
        } else if len == 0 {
            Frame::End
        } else {
            Frame::Record { line_number }
        })
    }
}

fn record_len(bytes: &[u8]) -> usize {
    bytes
        .strip_suffix(b"\r\n")
        .or_else(|| bytes.strip_suffix(b"\n"))
        .unwrap_or(bytes)
        .len()
}

#[derive(Default)]
struct SqlContext {
    state: SqlState,
    scanned: usize,
}

impl SqlContext {
    fn is_open(&mut self, bytes: &[u8]) -> bool {
        let unscanned = if self.scanned == 0 {
            let Some(header) = Header::parse(bytes) else {
                return false;
            };
            header.content
        } else {
            &bytes[self.scanned..]
        };
        self.state.scan(unscanned);
        self.scanned = bytes.len();
        self.state != SqlState::Text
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
