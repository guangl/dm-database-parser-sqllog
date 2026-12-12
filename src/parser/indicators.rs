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

/// 只截取从末尾连续验证成功的指标，SQL 末尾的空白原样保留。
pub(super) fn split(content: &[u8]) -> (&[u8], Indicators) {
    let mut metrics = Indicators::default();
    let window_start = content.len().saturating_sub(TRAILER_WINDOW);
    let window = content[window_start..].trim_ascii_end();
    if !matches!(window.last(), Some(b'.' | b')')) {
        return (content, metrics);
    }

    let mut start = content.len();
    let mut end = window.len();
    for colon in memrchr_iter(b':', window) {
        let Some(offset) = metrics.read_field(&window[..colon], &window[colon + 1..end]) else {
            break;
        };
        end = offset;
        start = window_start + offset;
    }
    (&content[..start], metrics)
}

impl Indicators {
    // 验证完整的值后才更新指标，并返回键的起点。逆序读取使重复键保留最左值。
    fn read_field(&mut self, prefix: &[u8], value: &[u8]) -> Option<usize> {
        let value = value.trim_ascii();
        let value = value.strip_suffix(b".").unwrap_or(value).trim_ascii_end();
        if let Some(rest) = prefix.strip_suffix(b"EXEC_ID") {
            self.exec_id = str::from_utf8(value).ok()?.parse().ok()?;
            Some(rest.len())
        } else if let Some(rest) = prefix.strip_suffix(b"ROWCOUNT") {
            let (number, b"rows") = number_and_unit(value)? else {
                return None;
            };
            self.rowcount = number.parse().ok()?;
            Some(rest.len())
        } else if let Some(rest) = prefix.strip_suffix(b"EXECTIME") {
            let (number, unit) = number_and_unit(value)?;
            let duration = DurationValue::parse(number)?;
            (self.exectime, self.source_exectime) = execution_time(duration, unit);
            Some(rest.len())
        } else {
            None
        }
    }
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

fn execution_time(duration: DurationValue, unit: &[u8]) -> (f32, Option<ExecutionTime>) {
    let value = duration.as_f64();
    match unit {
        b"us" => (
            (value / 1000.0) as f32,
            Some(ExecutionTime::Microseconds(duration)),
        ),
        b"ms" => (value as f32, Some(ExecutionTime::Milliseconds(duration))),
        // 兼容已有日志，未知单位保留数值，但不推断原始单位。
        _ => (value as f32, None),
    }
}
