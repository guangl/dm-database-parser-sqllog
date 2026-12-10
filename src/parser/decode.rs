use std::borrow::Cow;
use std::mem;
use std::sync::LazyLock;

use atoi::atoi;
use memchr::memmem::Finder;
use memchr::{memchr, memrchr};

use super::{FileEncodingHint, indicators};
use crate::{ParseError, Sqllog};

// 小记录反复使用迭代器的缓冲区；大 SQL 可将同一块内存交给调用方。
pub(super) const LARGE_RECORD_BYTES: usize = 1024 * 1024;

static META_END: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b") "));

pub(super) struct Header<'a> {
    timestamp: &'a str,
    metadata: &'a [u8],
    pub(super) content: &'a [u8],
}

impl<'a> Header<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let line = first_line(bytes);

        let timestamp = str::from_utf8(line.get(..23)?).ok()?;
        let open = 23 + memchr(b'(', &line[23..])?;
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

fn first_line(bytes: &[u8]) -> &[u8] {
    let line = &bytes[..memchr(b'\n', bytes).unwrap_or(bytes.len())];
    line.strip_suffix(b"\r").unwrap_or(line)
}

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
