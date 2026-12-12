//! 将一条完整记录解码为拥有独立字段的 Sqllog。

use std::borrow::Cow;
use std::mem;
use std::ops::Range;

use memchr::memchr;

use super::{FileEncodingHint, LARGE_RECORD_BYTES, header, indicators};
use crate::{ParseError, Sqllog};

#[cold]
fn invalid_format(line: &[u8], line_number: u64) -> ParseError {
    ParseError::InvalidFormat {
        raw: String::from_utf8_lossy(line).into_owned(),
        line_number,
    }
}

pub(super) fn parse(
    bytes: &mut Vec<u8>,
    encoding: FileEncodingHint,
    line_number: u64,
) -> Result<Sqllog, ParseError> {
    let header = header::Header::parse(bytes)
        .ok_or_else(|| invalid_format(header::first_line(bytes), line_number))?;
    let (tag, content) = split_tag(header.content);
    let tag = tag
        .and_then(|bytes| encoding.decode(bytes))
        .map(Cow::into_owned);
    let (body, metrics) = indicators::split(content);
    // content 是原始记录的后缀，指标位于 body 之后。ORA 前缀只会改变正文起点。
    let sql_end = bytes.len() - content.len() + body.len();
    let body = if tag.as_deref() == Some("ORA") {
        body.strip_prefix(b": ").unwrap_or(body)
    } else {
        body
    };

    let mut record = Sqllog {
        ts: header.timestamp.to_owned(),
        tag,
        exectime: metrics.exectime,
        source_exectime: metrics.source_exectime,
        rowcount: metrics.rowcount,
        exec_id: metrics.exec_id,
        ..Sqllog::default()
    };
    header::read_metadata(&encoding.decode_lossy(header.metadata), &mut record);
    record.sql = decode_sql(bytes, sql_end - body.len()..sql_end, encoding);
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

/// 只有以方括号包住、不含空格、最多 32 字节的标签才从正文移除。
fn split_tag(content: &[u8]) -> (Option<&[u8]>, &[u8]) {
    if let Some(rest) = content.strip_prefix(b"[")
        && let Some(end) = memchr(b']', &rest[..rest.len().min(33)])
        && !rest[..end].contains(&b' ')
    {
        return (Some(&rest[..end]), rest[end + 1..].trim_ascii_start());
    }
    (None, content)
}
