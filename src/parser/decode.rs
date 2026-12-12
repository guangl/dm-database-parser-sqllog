use std::borrow::Cow;
use std::mem;
use std::ops::Range;

use memchr::memchr;

use super::{
    FileEncodingHint, LARGE_RECORD_BYTES,
    header::{Header, strip_separator},
    indicators,
};
use crate::{ParseError, Sqllog};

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

pub(super) fn parse(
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

// 大 SQL 占整条记录至少一半时复用原始分配，避免短 SQL 长期持有大段元数据的空间。
fn decode_sql(bytes: &mut Vec<u8>, range: Range<usize>, encoding: FileEncodingHint) -> String {
    let body = &bytes[range.clone()];
    if body.len() < LARGE_RECORD_BYTES
        || body.len() < bytes.len() - body.len()
        || (encoding == FileEncodingHint::Gb18030 && !body.is_ascii())
    {
        return encoding.decode_lossy(body).into_owned();
    }

    let mut owned = mem::take(bytes);
    let len = range.len();
    owned.copy_within(range, 0);
    owned.truncate(len);
    String::from_utf8(owned)
        .unwrap_or_else(|error| encoding.decode_lossy(error.as_bytes()).into_owned())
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
