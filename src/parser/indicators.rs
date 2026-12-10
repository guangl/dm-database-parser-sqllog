use memchr::{memchr, memrchr_iter};

use crate::{DurationValue, ExecutionTime};

const TRAILER_WINDOW: usize = 256;

#[derive(Default)]
pub(super) struct Indicators {
    pub(super) exectime: f32,
    pub(super) source_exectime: Option<ExecutionTime>,
    pub(super) rowcount: u32,
    pub(super) exec_id: i64,
}

/// 从末尾逐项验证指标。每个值必须完整占据相邻指标之间的区间。
pub(super) fn split(content: &[u8]) -> (&[u8], Indicators) {
    let mut metrics = Indicators::default();
    let window_start = content.len().saturating_sub(TRAILER_WINDOW);
    let window = &content[window_start..];
    let mut end = window.trim_ascii_end().len();
    if !matches!(window.get(..end).and_then(|s| s.last()), Some(b'.' | b')')) {
        return (content, metrics);
    }

    let mut start = content.len();
    for colon in memrchr_iter(b':', &window[..end]) {
        let key = &window[..colon];
        let value = window[colon + 1..end].trim_ascii();
        let key_len = if key.ends_with(b"EXEC_ID") {
            let number = value.strip_suffix(b".").unwrap_or(value).trim_ascii();
            let Some(id) = str::from_utf8(number).ok().and_then(|s| s.parse().ok()) else {
                break;
            };
            metrics.exec_id = id;
            b"EXEC_ID".len()
        } else if key.ends_with(b"ROWCOUNT") {
            let Some((number, b"rows")) = number_and_unit(value) else {
                break;
            };
            let Ok(count) = number.parse() else { break };
            metrics.rowcount = count;
            b"ROWCOUNT".len()
        } else if key.ends_with(b"EXECTIME") {
            let Some((number, unit)) = number_and_unit(value) else {
                break;
            };
            let Some(duration) = DurationValue::parse(number) else {
                break;
            };
            metrics.exectime = duration.as_f64() as f32;
            metrics.source_exectime = match unit {
                b"us" => {
                    metrics.exectime = (duration.as_f64() / 1000.0) as f32;
                    Some(ExecutionTime::Microseconds(duration))
                }
                b"ms" => Some(ExecutionTime::Milliseconds(duration)),
                _ => None,
            };
            b"EXECTIME".len()
        } else {
            break;
        };
        end = colon - key_len;
        start = window_start + end;
    }
    (&content[..start], metrics)
}

fn number_and_unit(value: &[u8]) -> Option<(&str, &[u8])> {
    let value = value.strip_suffix(b".").unwrap_or(value).trim_ascii_end();
    let fields = value.strip_suffix(b")")?;
    let open = memchr(b'(', fields)?;
    let unit = &fields[open + 1..];
    if unit.is_empty() || !unit.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    Some((str::from_utf8(fields[..open].trim_ascii()).ok()?, unit))
}
