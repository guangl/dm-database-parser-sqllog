use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::str;

use ::encoding::{DecoderTrap, Encoding, all::GB18030};

use crate::error::{IoOperation, ParseError};

/// 文件编码提示，用于指示日志文件的字符编码。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum FileEncodingHint {
    /// 逐字段尝试 UTF-8，失败时尝试 GB18030。
    #[default]
    Auto,
    /// 文件使用 UTF-8 编码
    Utf8,
    /// 文件使用 GB18030 编码
    Gb18030,
}

impl FileEncodingHint {
    pub(super) fn decode(self, bytes: &[u8]) -> Option<Cow<'_, str>> {
        let utf8 = || str::from_utf8(bytes).ok().map(Cow::Borrowed);
        let gb18030 = || {
            GB18030
                .decode(bytes, DecoderTrap::Strict)
                .ok()
                .map(Cow::Owned)
        };
        match self {
            Self::Utf8 => utf8(),
            Self::Auto => utf8().or_else(gb18030),
            Self::Gb18030 => gb18030().or_else(utf8),
        }
    }

    pub(super) fn decode_lossy(self, bytes: &[u8]) -> Cow<'_, str> {
        self.decode(bytes)
            .unwrap_or_else(|| String::from_utf8_lossy(bytes))
    }

    pub(super) fn detect(file: &mut File, path: &Path) -> Result<Self, ParseError> {
        const HEAD_SIZE: usize = 64 * 1024;
        const TAIL_SIZE: u64 = 4 * 1024;

        let mut sample = Vec::with_capacity(HEAD_SIZE);
        file.take(HEAD_SIZE as u64)
            .read_to_end(&mut sample)
            .map_err(|error| IoOperation::Read.report(path, error))?;
        let head_len = sample.len() as u64;
        let mut is_utf8 = str::from_utf8(&sample).is_ok();

        let file_len = file
            .seek(SeekFrom::End(0))
            .map_err(|error| IoOperation::Seek.report(path, error))?;
        if file_len > head_len {
            let tail_start = file_len.saturating_sub(TAIL_SIZE).max(head_len);
            file.seek(SeekFrom::Start(tail_start))
                .map_err(|error| IoOperation::Seek.report(path, error))?;
            sample.clear();
            file.take(file_len - tail_start)
                .read_to_end(&mut sample)
                .map_err(|error| IoOperation::Read.report(path, error))?;
            is_utf8 &= str::from_utf8(&sample).is_ok();
        }
        Ok(if is_utf8 { Self::Utf8 } else { Self::Gb18030 })
    }
}
