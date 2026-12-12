//! 日志头的校验和定位。正常解码与记录边界恢复共用同一套字段规则。

use memchr::{memchr, memchr2_iter};

const TIMESTAMP_LEN: usize = 23;

pub(super) fn timestamp_shape(line: &[u8]) -> bool {
    line.len() >= TIMESTAMP_LEN
        && line.starts_with(b"20")
        && line[4] == b'-'
        && line[7] == b'-'
        && line[10] == b' '
        && line[13] == b':'
        && line[16] == b':'
        && line[19] == b'.'
}

pub(super) fn is_timestamp_start(line: &[u8]) -> bool {
    if !timestamp_shape(line) {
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

pub(super) fn first_line(bytes: &[u8]) -> &[u8] {
    let line = &bytes[..memchr(b'\n', bytes).unwrap_or(bytes.len())];
    line.strip_suffix(b"\r").unwrap_or(line)
}

pub(super) fn starts_metadata_field(bytes: &[u8]) -> bool {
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

fn metadata_start(line: &[u8]) -> Option<&[u8]> {
    line.get(TIMESTAMP_LEN..)?
        .trim_ascii_start()
        .strip_prefix(b"(")
}

// 超限时只保留行首，超长应用名的右括号可能还没读到。
pub(super) fn has_metadata_prefix(line: &[u8]) -> bool {
    metadata_start(line).is_some_and(|rest| {
        let rest = rest.trim_ascii_start();
        rest.starts_with(b")") || starts_metadata_field(rest)
    })
}

pub(super) struct Header<'a> {
    pub(super) timestamp: &'a str,
    pub(super) metadata: &'a [u8],
    pub(super) content: &'a [u8],
}

impl<'a> Header<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let line = first_line(bytes);
        if !is_timestamp_start(line) {
            return None;
        }
        let rest = metadata_start(line)?;
        // 应用名可能包含嵌套括号，只在最外层右括号处结束元数据。
        let mut depth = 0usize;
        let close = memchr2_iter(b'(', b')', rest).find(|&i| {
            if rest[i] == b'(' {
                depth += 1;
            } else if depth == 0 {
                return true;
            } else {
                depth -= 1;
            }
            false
        })?;
        let content = &bytes[line.len() - rest.len() + close + 1..];
        Some(Self {
            timestamp: str::from_utf8(&line[..TIMESTAMP_LEN]).ok()?,
            metadata: &rest[..close],
            content: content.strip_prefix(b" ").unwrap_or(content),
        })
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
}
