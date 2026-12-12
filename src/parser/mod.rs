mod builder;
mod decode;
mod encoding;
mod framing;
mod header;
mod indicators;
mod iterator;
#[cfg(test)]
mod tests;

pub use builder::LogParserBuilder;
pub use encoding::FileEncodingHint;
pub use iterator::LogIterator;

use std::fs::File;
use std::path::{Path, PathBuf};

use crate::error::{IoOperation, ParseError};

fn open_input(path: &Path) -> Result<File, ParseError> {
    File::open(path).map_err(|e| IoOperation::Open.report(path, e))
}

/// SQL 日志文件解析器。
///
/// 通过 [`LogParserBuilder`] 构建实例。每次调用 [`iter`](LogParser::iter) 时
/// 打开文件并以流式方式逐行读取，内存占用与文件大小无关。
pub struct LogParser {
    path: PathBuf,
    encoding: FileEncodingHint,
    max_record_bytes: usize,
}

impl LogParser {
    /// 打开文件并返回流式迭代器。
    pub fn iter(&self) -> Result<LogIterator, ParseError> {
        Ok(LogIterator::new(
            open_input(&self.path)?,
            self.path.clone(),
            self.encoding,
            self.max_record_bytes,
        ))
    }
}
