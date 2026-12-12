use std::borrow::Cow;
use std::mem;

use atoi::atoi;
use memchr::memchr;

use super::{
    FileEncodingHint,
    header::{Header, first_line, starts_metadata_field},
    indicators,
};
use crate::{ParseError, Sqllog};

// 小记录反复使用迭代器的缓冲区；大 SQL 可将同一块内存交给调用方。
pub(super) const LARGE_RECORD_BYTES: usize = 1024 * 1024;

#[cold]
fn invalid_format(line: &[u8], line_number: u64) -> ParseError {
    ParseError::InvalidFormat {
        raw: String::from_utf8_lossy(line).into_owned(),
        line_number,
    }
}

pub(super) fn parse_record_with_hint(
    bytes: &mut Vec<u8>,
    encoding: FileEncodingHint,
    line_number: u64,
) -> Result<Sqllog, ParseError> {
    let header =
        Header::parse(bytes).ok_or_else(|| invalid_format(first_line(bytes), line_number))?;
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
    read_metadata(&encoding.decode_lossy(header.metadata), &mut record);
    let body_len = body.len();
    record.sql = if body_len >= LARGE_RECORD_BYTES
        && body_len >= bytes.len() - body_len
        && (encoding != FileEncodingHint::Gb18030 || body.is_ascii())
    {
        let mut owned = mem::take(bytes);
        owned.copy_within(sql_end - body_len..sql_end, 0);
        owned.truncate(body_len);
        String::from_utf8(owned)
            .unwrap_or_else(|error| encoding.decode_lossy(error.as_bytes()).into_owned())
    } else {
        encoding.decode_lossy(body).into_owned()
    };
    Ok(record)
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

fn read_metadata(metadata: &str, record: &mut Sqllog) {
    let mut fields = metadata.split_ascii_whitespace().peekable();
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
            "appname" => {
                record.appname = value.to_owned();
                // 应用名可能带空格，或为空且直接跟着下一字段。
                while let Some(part) =
                    fields.next_if(|token| !starts_metadata_field(token.as_bytes()))
                {
                    if !record.appname.is_empty() {
                        record.appname.push(' ');
                    }
                    record.appname.push_str(part);
                }
            }
            _ => {}
        }
    }
}
