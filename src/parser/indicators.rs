use memchr::{memchr, memrchr_iter};

use crate::{DurationValue, ExecutionTime};

const TRAILER_WINDOW: usize = 256;

#[derive(Default)]
pub(super) struct Indicators {
    pub(super) exectime: f32,
    pub(super) source_exectime: Option<ExecutionTime>,
    pub(super) rowcount: u32,
    pub(super) exec_id: i64,
    pub(super) complete: bool,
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
    let mut seen = [false; 3];
    for colon in memrchr_iter(b':', &window[..end]) {
        // 使用完整正文检查左边界，避免窗口恰好从标识符中间开始。
        let key = &content[..window_start + colon];
        let matches_key = |name: &[u8]| {
            colon >= name.len()
                && key
                    .strip_suffix(name)
                    .is_some_and(|prefix| prefix.last().is_none_or(u8::is_ascii_whitespace))
        };
        let value = window[colon + 1..end].trim_ascii();
        let (slot, key_len) = if matches_key(b"EXEC_ID") {
            let number = value.strip_suffix(b".").unwrap_or(value).trim_ascii();
            let Some(id) = str::from_utf8(number).ok().and_then(|s| s.parse().ok()) else {
                break;
            };
            metrics.exec_id = id;
            (0, b"EXEC_ID".len())
        } else if matches_key(b"ROWCOUNT") {
            let Some((number, b"rows")) = number_and_unit(value) else {
                break;
            };
            let digits = number.strip_prefix('+').unwrap_or(number);
            if digits.is_empty() || !digits.as_bytes().iter().all(u8::is_ascii_digit) {
                break;
            }
            // 已验证为非空十进制数字，解析失败只可能是溢出。
            metrics.rowcount = digits.parse().unwrap_or(u32::MAX);
            (1, b"ROWCOUNT".len())
        } else if matches_key(b"EXECTIME") {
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
            (2, b"EXECTIME".len())
        } else {
            break;
        };
        end = colon - key_len;
        start = window_start + end;
        // 三个字段齐全后停止，避免把正文末尾的同名注释当成重复指标。
        seen[slot] = true;
        if seen == [true; 3] {
            metrics.complete = true;
            break;
        }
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
