//! 记录起点与首行解析共用相同的时间戳和元数据语法。

use memchr::{memchr, memchr3_iter};

use super::FileEncodingHint;
use crate::Sqllog;

pub(super) const TIMESTAMP_LEN: usize = 23;

/// 记录起始行按时间戳前缀及固定分隔符识别。
#[inline]
pub(super) fn is_timestamp_start(line: &[u8]) -> bool {
    line.len() >= TIMESTAMP_LEN
        && line.starts_with(b"20")
        && !line[..TIMESTAMP_LEN].contains(&b'\n')
        && line[4] == b'-'
        && line[7] == b'-'
        && line[10] == b' '
        && line[13] == b':'
        && line[16] == b':'
        && line[19] == b'.'
}

pub(super) fn valid_timestamp(line: &[u8]) -> bool {
    if !is_timestamp_start(line) {
        return false;
    }
    // 只接受 2000 至 2099 年，此范围内能被 4 整除的年份均是闰年。
    let pair = |i: usize| {
        let a = line[i].wrapping_sub(b'0');
        let b = line[i + 1].wrapping_sub(b'0');
        if a < 10 && b < 10 {
            a * 10 + b
        } else {
            u8::MAX
        }
    };
    let year = pair(2);
    let days = match pair(5) {
        2 => 28 + u8::from(year.is_multiple_of(4)),
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    year < 100
        && (1..=days).contains(&pair(8))
        && pair(11) < 24
        && pair(14) < 60
        && pair(17) < 60
        && line[20..23].iter().all(u8::is_ascii_digit)
}

/// 只消费格式自身的一个水平分隔符，保留 SQL 缩进和换行。
pub(super) fn strip_separator(bytes: &[u8]) -> &[u8] {
    match bytes {
        [b' ' | b'\t', tail @ ..] => tail,
        _ => bytes,
    }
}

fn metadata_start(line: &[u8]) -> Option<&[u8]> {
    trim_horizontal_start(line.get(TIMESTAMP_LEN..)?).strip_prefix(b"(")
}

fn trim_horizontal_start(mut rest: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', tail @ ..] = rest {
        rest = tail;
    }
    rest
}

/// 常规元数据前缀用于从未闭合的引号或注释中恢复下一条记录。
pub(super) fn has_metadata_prefix(line: &[u8]) -> bool {
    metadata_start(line).is_some_and(|meta| {
        let meta = trim_horizontal_start(meta);
        meta.starts_with(b")") || starts_metadata_field(meta)
    })
}

pub(super) struct Header<'a> {
    pub(super) timestamp: &'a str,
    metadata: &'a [u8],
    pub(super) content: &'a [u8],
}

impl<'a> Header<'a> {
    pub(super) fn has_fields(&self) -> bool {
        self.metadata.contains(&b':')
    }
    // 前一条 SQL 未闭合时，单个形似字段的短语也可能是字符串的一部分。
    pub(super) fn looks_like_record(&self) -> bool {
        let body = self.content.trim_ascii_start();
        if body.is_empty()
            || body.starts_with(b"[")
            || self
                .metadata
                .split(u8::is_ascii_whitespace)
                .filter(|s| starts_metadata_field(s))
                .nth(1)
                .is_some()
        {
            return true;
        }
        let first = body
            .split(|b| !b.is_ascii_alphabetic())
            .next()
            .unwrap_or_default();
        const COMMANDS: &[&[u8]] = &[
            b"SELECT",
            b"INSERT",
            b"UPDATE",
            b"DELETE",
            b"MERGE",
            b"WITH",
            b"CREATE",
            b"ALTER",
            b"DROP",
            b"TRUNCATE",
            b"CALL",
            b"BEGIN",
            b"DECLARE",
            b"COMMIT",
            b"ROLLBACK",
            b"SET",
            b"GRANT",
            b"REVOKE",
            b"EXPLAIN",
            b"EXECUTE",
        ];
        COMMANDS.iter().any(|cmd| first.eq_ignore_ascii_case(cmd))
    }

    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        // 分隔符匹配但数字损坏的记录仍要独立报错，不能拼入上一条 SQL。
        if !valid_timestamp(bytes) {
            return None;
        }
        let ts = &bytes[..TIMESTAMP_LEN];
        // 应用名称可能含括号。只扫描到首行的配对右括号，避免扫描整条大 SQL。
        let rest = metadata_start(bytes)?;
        let mut depth = 0usize;
        for i in memchr3_iter(b'(', b')', b'\n', rest) {
            match rest[i] {
                b'(' => depth += 1,
                b')' if depth == 0 => {
                    return Some(Self {
                        timestamp: str::from_utf8(ts).ok()?,
                        metadata: &rest[..i],
                        content: strip_separator(&rest[i + 1..]),
                    });
                }
                b')' => depth -= 1,
                _ => break,
            }
        }
        None
    }

    pub(super) fn read_metadata(&self, encoding: FileEncodingHint, record: &mut Sqllog) {
        let mut rest = self.metadata.trim_ascii_start();
        while !rest.is_empty() {
            let current = rest;
            let (token, tail) = word(rest);
            rest = tail;
            if let Some(ep) = token
                .strip_prefix(b"EP[")
                .and_then(|s| s.strip_suffix(b"]"))
            {
                if let Some(value) = str::from_utf8(ep).ok().and_then(|s| s.parse().ok()) {
                    record.ep = value;
                }
                continue;
            }

            let Some(colon) = memchr(b':', token) else {
                continue;
            };
            let key = &token[..colon];
            let mut value = &token[colon + 1..];
            let field = match key {
                b"sess" => &mut record.sess_id,
                b"thrd" => &mut record.thrd_id,
                b"user" => &mut record.username,
                b"trxid" => &mut record.trxid,
                b"stmt" => &mut record.statement,
                b"ip" => &mut record.client_ip,
                b"appname" => {
                    // 应用名可为空，也可以包含空格。直到下一个字段才结束。
                    while !rest.is_empty() && !starts_metadata_field(rest) {
                        rest = word(rest).1;
                    }
                    value = current[colon + 1..current.len() - rest.len()].trim_ascii();
                    &mut record.appname
                }
                _ => continue,
            };
            *field = encoding.decode_lossy(value).into_owned();
        }
    }
}

fn word(bytes: &[u8]) -> (&[u8], &[u8]) {
    let end = bytes
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(bytes.len());
    (&bytes[..end], bytes[end..].trim_ascii_start())
}

fn starts_metadata_field(bytes: &[u8]) -> bool {
    const PREFIXES: &[&[u8]] = &[
        b"EP[",
        b"sess:",
        b"thrd:",
        b"user:",
        b"trxid:",
        b"stmt:",
        b"ip:",
        b"appname:",
    ];
    PREFIXES.iter().any(|prefix| bytes.starts_with(prefix))
}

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
