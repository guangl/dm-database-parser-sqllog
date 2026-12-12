use std::borrow::Cow;
use std::mem;

use memchr::memchr;

use super::{
    FileEncodingHint,
    header::{Header, strip_separator},
    indicators,
};
use crate::{ParseError, Sqllog};

// 小记录反复使用迭代器的缓冲区；大 SQL 可将同一块内存交给调用方。
pub(super) const LARGE_RECORD_BYTES: usize = 1024 * 1024;

fn first_line(bytes: &[u8]) -> &[u8] {
    let line = &bytes[..memchr(b'\n', bytes).unwrap_or(bytes.len())];
    line.strip_suffix(b"\r").unwrap_or(line)
}

#[cold]
fn invalid_format(line: &[u8], line_number: u64, encoding: FileEncodingHint) -> ParseError {
    ParseError::InvalidFormat {
        raw: encoding.decode_lossy(line).into_owned(),
        line_number,
    }
}

pub(super) fn parse_record_with_hint(
    bytes: &mut Vec<u8>,
    encoding: FileEncodingHint,
    line_number: u64,
) -> Result<Sqllog, ParseError> {
    let header = Header::parse(bytes)
        .ok_or_else(|| invalid_format(first_line(bytes), line_number, encoding))?;
    let (tag, content) = split_tag(header.content);
    let mut record = Sqllog {
        ts: header.timestamp.to_owned(),
        tag: tag
            .and_then(|bytes| encoding.decode(bytes))
            .map(Cow::into_owned),
        ..Sqllog::default()
    };
    header.read_metadata(encoding, &mut record);
    let content = if record.tag.as_deref() == Some("ORA") {
        content.strip_prefix(b": ").unwrap_or(content)
    } else {
        content
    };
    let body_len = indicators::split(content, &mut record).len();
    let start = bytes.len() - content.len();
    record.sql = decode_sql(bytes, start..start + body_len, encoding);
    Ok(record)
}

fn decode_sql(
    bytes: &mut Vec<u8>,
    sql: std::ops::Range<usize>,
    encoding: FileEncodingHint,
) -> String {
    let body = &bytes[sql.clone()];
    let body_len = body.len();
    if body_len >= LARGE_RECORD_BYTES
        && body_len >= bytes.len() - body_len
        && (encoding != FileEncodingHint::Gb18030 || body.is_ascii())
    {
        let mut owned = mem::take(bytes);
        owned.copy_within(sql, 0);
        owned.truncate(body_len);
        String::from_utf8(owned)
            .unwrap_or_else(|error| encoding.decode_lossy(error.as_bytes()).into_owned())
    } else {
        encoding.decode_lossy(body).into_owned()
    }
}

/// 只有以方括号包住、不含空白、长度为 1 到 32 字节的标签才从正文移除。
fn split_tag(content: &[u8]) -> (Option<&[u8]>, &[u8]) {
    if let Some(rest) = content.strip_prefix(b"[")
        && let Some(end) = memchr(b']', &rest[..rest.len().min(33)])
        && end != 0
        && !rest[..end].iter().any(u8::is_ascii_whitespace)
    {
        return (Some(&rest[..end]), strip_separator(&rest[end + 1..]));
    }
    (None, content)
}
