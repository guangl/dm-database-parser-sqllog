use memchr::{memchr3, memmem, memrchr};

// 遇到候选记录头时，增量检查前文是否仍在跨行 SQL 中。
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum SqlState {
    #[default]
    Text,
    Quoted(u8),
    BlockComment,
}

impl SqlState {
    pub(super) fn scan(&mut self, bytes: &[u8]) {
        // 没有引号或块注释起点时，行注释也不会改变下一行的状态。
        if *self == Self::Text && memchr3(b'\'', b'"', b'/', bytes).is_none() {
            return;
        }
        self.scan_bytes(bytes);
    }

    // 当候选行单独解析时已配对的引号不能拿来闭合上条记录，例如 SELECT 'a--b'。
    pub(super) fn closes_on(mut self, line: &[u8]) -> bool {
        if self == Self::BlockComment {
            // 下条语句自己的 /* ... */ 和字符串中的 */ 不结束上一条注释。
            let Some(end) = memmem::find(line, b"*/") else {
                return false;
            };
            let mut standalone = Self::Text;
            return !standalone.scan_bytes(&line[..end]) && standalone == Self::Text;
        }
        if let Self::Quoted(_) = self {
            let mut standalone = Self::Text;
            standalone.scan(line);
            if standalone != self {
                return false;
            }
        }
        self.scan(line);
        self == Self::Text
    }

    // 指标向前扫描遇到重复项时，用同一套引号规则区分行注释和字符串里的 "--"。
    pub(super) fn ends_in_line_comment(bytes: &[u8]) -> bool {
        let line_start = memrchr(b'\n', bytes).map_or(0, |i| i + 1);
        memmem::find(&bytes[line_start..], b"--").is_some() && Self::Text.scan_bytes(bytes)
    }

    // 返回末尾是否仍处于行注释中。增量扫描只在物理行之间断开。
    fn scan_bytes(&mut self, bytes: &[u8]) -> bool {
        let mut chars = bytes.iter().copied().peekable();
        while let Some(ch) = chars.next() {
            match (*self, ch) {
                (Self::Text, b'\'' | b'"') => *self = Self::Quoted(ch),
                (Self::Text, b'-') if chars.next_if_eq(&b'-').is_some() => {
                    if !chars.by_ref().any(|c| c == b'\n') {
                        return true;
                    }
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
        false
    }
}
