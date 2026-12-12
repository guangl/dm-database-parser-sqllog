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
            // 会话号、IP 等 ASCII 字段无需调用 GB18030 转码器。
            Self::Gb18030 if bytes.is_ascii() => utf8(),
            Self::Gb18030 => gb18030().or_else(utf8),
        }
    }

    pub(super) fn decode_lossy(self, bytes: &[u8]) -> Cow<'_, str> {
        self.decode(bytes)
            .unwrap_or_else(|| String::from_utf8_lossy(bytes))
    }
}
// 显式 Auto 保持逐字段解码。混合文件先确定本条记录的编码，再一起解码用户名和正文。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Decoding {
    Hint(FileEncodingHint),
    Mixed,
}

impl Decoding {
    pub(super) fn for_record(self, bytes: &[u8]) -> FileEncodingHint {
        match self {
            Self::Hint(hint) => hint,
            Self::Mixed if str::from_utf8(bytes).is_ok() => FileEncodingHint::Utf8,
            Self::Mixed => FileEncodingHint::Gb18030,
        }
    }

    pub(super) fn detect(file: &mut File, path: &Path) -> Result<Self, ParseError> {
        const HEAD_SIZE: usize = 64 * 1024;
        const TAIL_SIZE: u64 = 4 * 1024;

        let mut sample = Vec::with_capacity(HEAD_SIZE + TAIL_SIZE as usize);
        file.take(HEAD_SIZE as u64)
            .read_to_end(&mut sample)
            .map_err(|error| IoOperation::Read.report(path, error))?;
        let head_len = sample.len() as u64;

        let file_len = file
            .seek(SeekFrom::End(0))
            .map_err(|error| IoOperation::Seek.report(path, error))?;
        let tail_start = file_len.saturating_sub(TAIL_SIZE).max(head_len);
        if file_len > head_len {
            file.seek(SeekFrom::Start(tail_start))
                .map_err(|error| IoOperation::Seek.report(path, error))?;
            file.take(file_len - tail_start)
                .read_to_end(&mut sample)
                .map_err(|error| IoOperation::Read.report(path, error))?;
        }
        let gap = (tail_start > head_len).then_some(head_len as usize);
        Ok(Self::from_sample(&sample, gap))
    }

    // 相邻样本按整段验证。中间确实有缺口时，两端可能各只采到一个 UTF-8 字符的一部分。
    fn from_sample(sample: &[u8], gap: Option<usize>) -> Self {
        let (head, tail) = sample.split_at(gap.unwrap_or(sample.len()));
        let head = match str::from_utf8(head) {
            Ok(_) => head,
            Err(error) if gap.is_some() && error.error_len().is_none() => {
                &head[..error.valid_up_to()]
            }
            Err(_) => return non_utf8_sample(head, tail),
        };
        let cut = tail
            .iter()
            .take(3)
            .take_while(|&&b| (0x80..=0xbf).contains(&b))
            .count();
        let tail = &tail[cut..];
        if str::from_utf8(tail).is_err() {
            non_utf8_sample(head, tail)
        } else if head.is_ascii() && tail.is_ascii() {
            // ASCII 同时兼容两种编码。留到字段包含非 ASCII 时再判断。
            Self::Hint(FileEncodingHint::Auto)
        } else {
            Self::Hint(FileEncodingHint::Utf8)
        }
    }
}

// 不能仅凭单个兼容 UTF-8 的双字节序列判定混合编码，例如 GB18030 的“鲁”。
// 同时出现无效 UTF-8 和含三、四字节 UTF-8 字符的有效行时，按记录判断。
fn non_utf8_sample(head: &[u8], tail: &[u8]) -> Decoding {
    let mixed = [head, tail].into_iter().any(|bytes| {
        bytes
            .split(|&b| b == b'\n')
            .any(|line| line.iter().any(|&b| b >= 0xe0) && str::from_utf8(line).is_ok())
    });
    if mixed {
        Decoding::Mixed
    } else {
        Decoding::Hint(FileEncodingHint::Gb18030)
    }
}

#[cfg(test)]
mod tests {
    use super::FileEncodingHint::{Auto, Gb18030, Utf8};

    #[test]
    fn only_disjoint_samples_may_end_in_a_partial_character() {
        let detect = |s: &[u8], gap| super::Decoding::from_sample(s, gap).for_record(s);
        assert_eq!(detect(b"\xe8\xbe", None), Gb18030);
        assert_eq!(detect(b"\xe8\xbe\xa6", Some(2)), Auto);
        assert_eq!(detect(b"\xe8\xbe\xa6", None), Utf8);
        assert_eq!(detect(b"\xff\x80", Some(1)), Gb18030);
        assert_eq!(detect(b"x\x80\x80\x80\x80", Some(1)), Gb18030);
        assert_eq!(detect(b"abc\xd6\xd0", Some(3)), Gb18030);
    }
}
