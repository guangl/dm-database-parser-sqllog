use std::io::Seek;
use std::path::{Path, PathBuf};

use super::{FileEncodingHint, LogIterator, LogParser, encoding::Decoding, open_input};
use crate::error::{IoOperation, ParseError};

/// 配置并构建 [`LogParser`] 的构建器模式 API。
pub struct LogParserBuilder {
    path: PathBuf,
    encoding_hint: Option<FileEncodingHint>,
    max_record_bytes: usize,
}

impl LogParserBuilder {
    /// 创建一个新的 `LogParserBuilder`。
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            encoding_hint: None,
            max_record_bytes: usize::MAX,
        }
    }

    /// 指定编码策略并跳过文件采样。传入 [`FileEncodingHint::Auto`] 可逐字段判断编码。
    pub fn encoding_hint(mut self, hint: FileEncodingHint) -> Self {
        self.encoding_hint = Some(hint);
        self
    }

    /// 限制单条原始记录的字节数，默认无限制。记录内的换行计入，文件起始的 UTF-8 BOM 和记录末尾的 LF 或 CRLF 除外。
    /// 超限时迭代器返回一次 [`ParseError::RecordTooLarge`]，随后可继续读取下一条记录。
    pub fn max_record_bytes(mut self, bytes: usize) -> Self {
        self.max_record_bytes = bytes;
        self
    }

    /// 构建并返回 [`LogParser`] 实例。
    ///
    /// 未指定编码时，分别从文件头尾读取最多 64 KiB 和 4 KiB 用于编码探测。
    pub fn build(self) -> Result<LogParser, ParseError> {
        let encoding = match self.encoding_hint {
            Some(hint) => Decoding::Hint(hint),
            None => Decoding::detect(&mut open_input(&self.path)?, &self.path)?,
        };
        Ok(LogParser {
            path: self.path,
            encoding,
            max_record_bytes: self.max_record_bytes,
        })
    }

    /// 一次性读取直接复用探测时打开的文件，各条记录来自同一文件句柄。
    pub fn records(self) -> Result<LogIterator, ParseError> {
        let mut file = open_input(&self.path)?;
        let encoding = match self.encoding_hint {
            Some(hint) => Decoding::Hint(hint),
            None => {
                let detected = Decoding::detect(&mut file, &self.path)?;
                file.rewind()
                    .map_err(|error| IoOperation::Seek.report(&self.path, error))?;
                detected
            }
        };
        Ok(LogIterator::new(
            file,
            self.path,
            encoding,
            self.max_record_bytes,
        ))
    }
}
