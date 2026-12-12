mod builder;
mod decode;
mod encoding;
mod framing;
mod header;
mod indicators;
mod iterator;
mod sql;
#[cfg(test)]
mod tests;

pub use builder::{LogParser, LogParserBuilder};
pub use encoding::FileEncodingHint;
pub use iterator::LogIterator;

// 小记录复用输入缓冲区，大记录优先交给 SQL 字符串或在处理后释放。
const LARGE_RECORD_BYTES: usize = 1024 * 1024;
