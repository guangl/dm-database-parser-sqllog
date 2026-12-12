use std::fs::File;
use std::io::BufReader;
use std::iter::FusedIterator;
use std::path::PathBuf;

use super::{
    FileEncodingHint,
    decode::{LARGE_RECORD_BYTES, parse_record_with_hint},
    framing::{Frame, FrameReader},
};
use crate::{IoOperation, ParseError, Sqllog};

/// SQL 日志记录的流式迭代器。
pub struct LogIterator {
    frames: FrameReader<BufReader<File>>,
    path: PathBuf,
    encoding: FileEncodingHint,
    bytes: Vec<u8>,
    done: bool,
}

impl LogIterator {
    pub(super) fn new(
        file: File,
        path: PathBuf,
        encoding: FileEncodingHint,
        max_bytes: usize,
    ) -> Self {
        Self {
            frames: FrameReader::new(BufReader::with_capacity(64 * 1024, file), max_bytes),
            path,
            encoding,
            bytes: Vec::new(),
            done: false,
        }
    }
}

impl Iterator for LogIterator {
    type Item = Result<Sqllog, ParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let item = match self.frames.read(&mut self.bytes) {
            Ok(Frame::End) => {
                self.done = true;
                return None;
            }
            Ok(Frame::Record { line_number }) => {
                parse_record_with_hint(&mut self.bytes, self.encoding, line_number)
            }
            Ok(Frame::TooLarge {
                line_number,
                max_bytes,
            }) => Err(ParseError::RecordTooLarge {
                line_number,
                max_bytes,
            }),
            Err(error) => {
                self.done = true;
                Err(IoOperation::Read.report(&self.path, error))
            }
        };
        // 超限、转码和大元数据都可能留下空闲的大缓冲区。
        if self.bytes.capacity() >= LARGE_RECORD_BYTES {
            self.bytes = Vec::new();
        }
        Some(item)
    }
}

impl FusedIterator for LogIterator {}
