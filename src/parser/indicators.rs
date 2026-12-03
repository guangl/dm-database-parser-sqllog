use memchr::{memchr, memmem};

use crate::{DurationValue, ExecutionTime};

const EXECTIME: &[u8] = b"EXECTIME:";
const ROWCOUNT: &[u8] = b"ROWCOUNT:";
const EXEC_ID: &[u8] = b"EXEC_ID:";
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
    if let Some(start) = trailer_start(content) {
        let metrics = Indicators::parse(&content[start..]);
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

fn trailer_start(content: &[u8]) -> Option<usize> {
    let last = content.iter().rev().find(|&&b| b != b'\n' && b != b'\r');
    if !matches!(last, Some(b'.' | b')')) {
        return None;
    }
    let window_start = content.len().saturating_sub(TRAILER_WINDOW);
    let window = &content[window_start..];
    // 每个关键字各取最后一次出现的位置，再选择最靠前的那个。
    [EXECTIME, ROWCOUNT, EXEC_ID]
        .into_iter()
        .filter_map(|key| memmem::rfind(window, key))
        .min()
        .map(|pos| window_start + pos)
}

impl Indicators {
    fn parse(trailer: &[u8]) -> Self {
        let mut metrics = Self::default();
        if let Some((text, unit)) = value(trailer, EXECTIME, b'(')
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
        metrics.rowcount = value(trailer, ROWCOUNT, b'(')
            .and_then(|(text, _)| text.parse().ok())
            .unwrap_or_default();
        metrics.exec_id = value(trailer, EXEC_ID, b'.')
            .and_then(|(text, _)| text.parse().ok())
            .unwrap_or_default();
        metrics
    }
}

/// 截取某个指标第一次出现后的数值及单位或结束符。最后一个 EXEC_ID 也可能没有点号。
fn value<'a>(trailer: &'a [u8], key: &[u8], terminator: u8) -> Option<(&'a str, &'a [u8])> {
    let pos = memmem::find(trailer, key)? + key.len();
    let rest = &trailer[pos..];
    let end = match memchr(terminator, rest) {
        Some(end) => end,
        None if key == EXEC_ID => rest.len(),
        None => return None,
    };
    let text = str::from_utf8(rest[..end].trim_ascii()).ok()?;
    Some((text, &rest[end..]))
}
