use memchr::{memchr, memrchr_iter};

use crate::{DurationValue, ExecutionTime, Sqllog};

const TRAILER_WINDOW: usize = 256;

/// 从右向左只接受连续的完整指标。重复指标按日志中首次出现的值处理。
pub(super) fn split<'a>(content: &'a [u8], record: &mut Sqllog) -> &'a [u8] {
    let offset = content.len().saturating_sub(TRAILER_WINDOW);
    let window = content[offset..].trim_ascii_end();
    if !matches!(window.last(), Some(b'.' | b')')) {
        return content;
    }

    let mut seen = 0u8;
    let mut body = content;
    for pos in memrchr_iter(b':', window) {
        let colon = offset + pos;
        let Some((key, start)) = indicator_key(content, colon, offset) else {
            break;
        };
        let bit = 1 << (key as u8);
        if seen & bit != 0 && super::sql::SqlState::ends_in_line_comment(&content[..start]) {
            break;
        }
        seen |= bit;
        let value = body[colon + 1..].trim_ascii();
        let value = value.strip_suffix(b".").unwrap_or(value).trim_ascii_end();
        if key.read(value, record).is_none() {
            break;
        }
        body = &body[..start];
    }
    body
}

#[derive(Clone, Copy)]
enum Indicator {
    ExecId,
    RowCount,
    ExecTime,
}

fn indicator_key(content: &[u8], colon: usize, offset: usize) -> Option<(Indicator, usize)> {
    let prefix = &content[offset..colon];
    let (key, len) = if prefix.ends_with(b"EXEC_ID") {
        (Indicator::ExecId, b"EXEC_ID".len())
    } else if prefix.ends_with(b"ROWCOUNT") {
        (Indicator::RowCount, b"ROWCOUNT".len())
    } else if prefix.ends_with(b"EXECTIME") {
        (Indicator::ExecTime, b"EXECTIME".len())
    } else {
        return None;
    };
    let start = colon - len;
    // 即使关键词恰好落在窗口起点，也要查看它前面的实际字节。
    if start != 0
        && !content[start - 1].is_ascii_whitespace()
        && !matches!(content[start - 1], b';' | b')')
    {
        return None;
    }
    Some((key, start))
}

impl Indicator {
    fn read(self, value: &[u8], record: &mut Sqllog) -> Option<()> {
        match self {
            Self::ExecId => {
                record.exec_id = integer(str::from_utf8(value).ok()?)?;
            }
            Self::RowCount => {
                let (number, b"rows") = number_and_unit(value)? else {
                    return None;
                };
                record.rowcount = match number.parse::<u32>() {
                    Ok(n) => n,
                    Err(_)
                        if number
                            .strip_prefix('+')
                            .unwrap_or(number)
                            .bytes()
                            .all(|b| b.is_ascii_digit())
                            && number.ends_with(|c: char| c.is_ascii_digit()) =>
                    {
                        u32::MAX
                    }
                    Err(_) => integer(number)?,
                };
            }
            Self::ExecTime => {
                let (number, unit) = number_and_unit(value)?;
                let duration = DurationValue::parse(number)?;
                record.source_exectime = match unit {
                    b"us" => Some(ExecutionTime::Microseconds(duration)),
                    b"ms" => Some(ExecutionTime::Milliseconds(duration)),
                    _ => None,
                };
                record.exectime = record
                    .source_exectime
                    .map_or(0.0, ExecutionTime::milliseconds);
            }
        }
        Some(())
    }
}

// 全数字但超出目标字段范围时保留其余指标。含有非数字的文本仍属于 SQL。
fn integer<T: std::str::FromStr + Default>(number: &str) -> Option<T> {
    number.parse().ok().or_else(|| {
        let digits = number.strip_prefix(['-', '+']).unwrap_or(number);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(T::default)
    })
}

fn number_and_unit(value: &[u8]) -> Option<(&str, &[u8])> {
    let fields = value.strip_suffix(b")")?;
    let open = memchr(b'(', fields)?;
    let unit = &fields[open + 1..];
    if unit.is_empty() || !unit.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    Some((str::from_utf8(fields[..open].trim_ascii()).ok()?, unit))
}
