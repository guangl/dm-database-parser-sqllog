use std::borrow::Cow;
use std::sync::LazyLock;

use atoi::atoi;
use memchr::memmem::Finder;
use memchr::{memchr, memrchr};

use super::{FileEncodingHint, indicators};
use crate::{ParseError, Sqllog};

static META_END: LazyLock<Finder<'static>> = LazyLock::new(|| Finder::new(b") "));

struct Header<'a> {
    timestamp: &'a str,
    metadata: &'a [u8],
    content: &'a [u8],
}

impl<'a> Header<'a> {
    fn parse(bytes: &'a [u8], line_number: u64) -> Result<Self, ParseError> {
        let line = &bytes[..memchr(b'\n', bytes).unwrap_or(bytes.len())];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let invalid = || invalid_format(line, line_number);

        let timestamp =
            str::from_utf8(line.get(..23).ok_or_else(invalid)?).map_err(|_| invalid())?;
        let open = 23 + memchr(b'(', &line[23..]).ok_or_else(invalid)?;
        let metadata_start = open + 1;
        let metadata_and_body = &line[metadata_start..];
        let close = META_END
            .find(metadata_and_body)
            .or_else(|| memrchr(b')', metadata_and_body))
            .ok_or_else(invalid)?;
        let content = &bytes[metadata_start + close + 1..];
        Ok(Self {
            timestamp,
            metadata: &metadata_and_body[..close],
            content: content.strip_prefix(b" ").unwrap_or(content),
        })
    }
}

#[cold]
fn invalid_format(line: &[u8], line_number: u64) -> ParseError {
    ParseError::InvalidFormat {
        raw: String::from_utf8_lossy(line).into_owned(),
        line_number,
    }
}

pub(super) fn parse_record_with_hint(
    bytes: &[u8],
    encoding: FileEncodingHint,
    line_number: u64,
) -> Result<Sqllog, ParseError> {
    let header = Header::parse(bytes, line_number)?;
    let (tag, content) = split_tag(header.content);
    let tag = tag
        .and_then(|bytes| encoding.decode(bytes))
        .map(Cow::into_owned);
    let (body, metrics) = indicators::split(content);
    let body = if tag.as_deref() == Some("ORA") {
        body.strip_prefix(b": ").unwrap_or(body)
    } else {
        body
    };

    let mut record = Sqllog {
        ts: header.timestamp.to_owned(),
        tag,
        sql: encoding.decode_lossy(body).into_owned(),
        exectime: metrics.exectime,
        source_exectime: metrics.source_exectime,
        rowcount: metrics.rowcount,
        exec_id: metrics.exec_id,
        ..Sqllog::default()
    };
    read_metadata(&encoding.decode_lossy(header.metadata), &mut record);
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
                // 部分日志在 appname: 和应用名之间留空格，下一项也可能已是 IP。
                if let Some(name) = fields.next_if(|s| !s.starts_with("ip:")) {
                    record.appname = name.to_owned();
                }
            }
            "appname" => record.appname = value.to_owned(),
            _ => {}
        }
    }
}
