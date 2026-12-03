use std::io::Seek;
use std::path::{Path, PathBuf};

use super::{FileEncodingHint, LogIterator, LogParser, open_input};
use crate::error::{IoOperation, ParseError};

/// 配置并构建 [`LogParser`] 的构建器模式 API。
pub struct LogParserBuilder {
    path: PathBuf,
    encoding_hint: Option<FileEncodingHint>,
}

impl LogParserBuilder {
    /// 创建一个新的 `LogParserBuilder`。
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            encoding_hint: None,
        }
    }

    /// 指定编码策略并跳过文件采样。传入 [`FileEncodingHint::Auto`] 可逐字段判断编码。
    pub fn encoding_hint(mut self, hint: FileEncodingHint) -> Self {
        self.encoding_hint = Some(hint);
        self
    }

    /// 构建并返回 [`LogParser`] 实例。
    ///
    /// 未指定编码时，分别从文件头尾读取最多 64 KiB 和 4 KiB 用于编码探测。
    pub fn build(self) -> Result<LogParser, ParseError> {
        let encoding = match self.encoding_hint {
            Some(hint) => hint,
            None => FileEncodingHint::detect(&mut open_input(&self.path)?, &self.path)?,
        };
        Ok(LogParser {
            path: self.path,
            encoding,
        })
    }

    /// 一次性读取直接复用探测时打开的文件，各条记录来自同一文件句柄。
    pub(crate) fn into_iter(self) -> Result<LogIterator, ParseError> {
        let mut file = open_input(&self.path)?;
        let encoding = match self.encoding_hint {
            Some(hint) => hint,
            None => {
                let detected = FileEncodingHint::detect(&mut file, &self.path)?;
                file.rewind()
                    .map_err(|error| IoOperation::Seek.report(&self.path, error))?;
                detected
            }
        };
        Ok(LogIterator::new(file, self.path, encoding))
    }
}
