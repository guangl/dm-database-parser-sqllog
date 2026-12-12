//! 日志首行的轻量边界判断和完整字段解析共享同一份格式定义。

use std::sync::LazyLock;

use atoi::atoi;
use memchr::memmem::Finder;
use memchr::{memchr, memrchr};

use crate::Sqllog;

const TIMESTAMP_LEN: usize = 23;
// 常规记录头中最长的首字段标记为 " (appname:"。
pub(super) const HEADER_PREFIX_LEN: usize = TIMESTAMP_LEN + b" (appname:".len();

/// 记录起始行按时间戳前缀及固定分隔符识别。
#[inline]
pub(super) fn is_timestamp_start(line: &[u8]) -> bool {
    line.len() >= TIMESTAMP_LEN
        && line.starts_with(b"20")
        && line[4] == b'-'
        && line[7] == b'-'
        && line[10] == b' '
        && line[13] == b':'
        && line[16] == b':'
        && line[19] == b'.'
}

// 调用前已检查时间戳。合法的元数据前缀优先于上一条 SQL 中未闭合的引号。
pub(super) fn has_metadata_prefix(line: &[u8]) -> bool {
    line[TIMESTAMP_LEN..]
        .trim_ascii_start()
        .strip_prefix(b"(")
        .is_some_and(|meta| meta.starts_with(b")") || starts_metadata_field(meta))
}

static META_END: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b") "));

pub(super) struct Header<'a> {
    pub(super) timestamp: &'a str,
    pub(super) metadata: &'a [u8],
    pub(super) content: &'a [u8],
}

impl<'a> Header<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let line = first_line(bytes);

        let timestamp = str::from_utf8(line.get(..TIMESTAMP_LEN)?).ok()?;
        let open = TIMESTAMP_LEN + memchr(b'(', &line[TIMESTAMP_LEN..])?;
        let metadata_start = open + 1;
        let metadata_and_body = &line[metadata_start..];
        let close = META_END
            .find(metadata_and_body)
            .or_else(|| memrchr(b')', metadata_and_body))?;
        let content = &bytes[metadata_start + close + 1..];
        Some(Self {
            timestamp,
            metadata: &metadata_and_body[..close],
            content: content.strip_prefix(b" ").unwrap_or(content),
        })
    }
}

pub(super) fn first_line(bytes: &[u8]) -> &[u8] {
    let line = &bytes[..memchr(b'\n', bytes).unwrap_or(bytes.len())];
    line.strip_suffix(b"\r").unwrap_or(line)
}

pub(super) fn read_metadata(metadata: &str, record: &mut Sqllog) {
    let mut fields = metadata
        .split(' ')
        .filter(|token| !token.is_empty())
        .peekable();
    while let Some(field) = fields.next() {
        if let Some(ep) = field.strip_prefix("EP[").and_then(|s| s.strip_suffix(']')) {
            if let Some(value) = atoi::<u8>(ep.as_bytes()) {
                record.ep = value;
            }
            continue;
        }
        let Some((key, value)) = field.split_once(':') else {
            continue;
        };
        match key {
            "sess" => record.sess_id = value.to_owned(),
            "thrd" => record.thrd_id = value.to_owned(),
            "user" => record.username = value.to_owned(),
            "trxid" => record.trxid = value.to_owned(),
            "stmt" => record.statement = value.to_owned(),
            "ip" => record.client_ip = value.to_owned(),
            "appname" if value.is_empty() => {
                // 应用名可以与冒号分开，也可以留空并直接进入下一字段。
                if let Some(name) = fields.next_if(|token| !starts_metadata_field(token.as_bytes()))
                {
                    record.appname = name.to_owned();
                }
            }
            "appname" => record.appname = value.to_owned(),
            _ => {}
        }
    }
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
