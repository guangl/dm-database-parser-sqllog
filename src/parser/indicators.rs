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

/// 分离 SQL 和末尾指标。SQL 本身可以包含指标关键字，只有数值验证通过才截断。
pub(super) fn split(content: &[u8]) -> (&[u8], Indicators) {
    if let Some((start, fields)) = trailer_fields(content) {
        let metrics = Indicators::parse(fields);
        if metrics.source_exectime.is_some()
            || metrics.exectime != 0.0
            || metrics.rowcount != 0
            || metrics.exec_id != 0
        {
            return (&content[..start], metrics);
        }
    }
    (content, Indicators::default())
}

fn trailer_fields(content: &[u8]) -> Option<(usize, [Option<&[u8]>; 3])> {
    let last = content.iter().rev().find(|&&b| b != b'\n' && b != b'\r');
    if !matches!(last, Some(b'.' | b')')) {
        return None;
    }
    let window_start = content.len().saturating_sub(TRAILER_WINDOW);
    let window = &content[window_start..];
    let mut offsets = [None; 3];
    let mut trailer = None;
    for colon in memrchr_iter(b':', window) {
        let key = &window[..colon];
        let (slot, len) = match key.last() {
            Some(b'E') if key.ends_with(b"EXECTIME") => (0, b"EXECTIME".len()),
            Some(b'T') if key.ends_with(b"ROWCOUNT") => (1, b"ROWCOUNT".len()),
            Some(b'D') if key.ends_with(b"EXEC_ID") => (2, b"EXEC_ID".len()),
            _ => continue,
        };
        // 每遇到一种新指标，尾段起点才向前移动。保留此时段内各指标的首次数值。
        let new_key = offsets[slot].replace(colon + 1).is_none();
        if new_key {
            trailer = Some((window_start + colon - len, offsets));
            if offsets.iter().all(Option::is_some) {
                break;
            }
        }
    }
    trailer.map(|(start, offsets)| (start, offsets.map(|pos| pos.map(|pos| &window[pos..]))))
}

impl Indicators {
    fn parse([exectime, rowcount, exec_id]: [Option<&[u8]>; 3]) -> Self {
        let mut metrics = Self::default();
        if let Some((text, unit)) = exectime.and_then(number_and_unit)
            && let Some(duration) = DurationValue::parse(text)
        {
            if unit.starts_with(b"(us)") {
                metrics.source_exectime = Some(ExecutionTime::Microseconds(duration));
                metrics.exectime = (duration.as_f64() / 1000.0) as f32;
            } else {
                metrics.exectime = duration.as_f64() as f32;
                if unit.starts_with(b"(ms)") {
                    metrics.source_exectime = Some(ExecutionTime::Milliseconds(duration));
                }
            }
        }
        metrics.rowcount = rowcount
            .and_then(number_and_unit)
            .and_then(|(text, _)| text.parse().ok())
            .unwrap_or_default();
        metrics.exec_id = exec_id
            .and_then(|rest| {
                let end = memchr(b'.', rest).unwrap_or(rest.len());
                str::from_utf8(rest[..end].trim_ascii()).ok()?.parse().ok()
            })
            .unwrap_or_default();
        metrics
    }
}

fn number_and_unit(rest: &[u8]) -> Option<(&str, &[u8])> {
    let end = memchr(b'(', rest)?;
    let text = str::from_utf8(rest[..end].trim_ascii()).ok()?;
    Some((text, &rest[end..]))
}
