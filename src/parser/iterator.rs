use std::fs::File;
use std::io::BufReader;
use std::iter::FusedIterator;
use std::path::PathBuf;

use super::{
    decode,
    encoding::Decoding,
    framing::{Frame, FrameReader, clear_record},
};
use crate::{IoOperation, ParseError, Sqllog};

/// SQL 日志记录的流式迭代器。
pub struct LogIterator {
    frames: FrameReader<BufReader<File>>,
    path: PathBuf,
    encoding: Decoding,
    bytes: Vec<u8>,
}

impl LogIterator {
    pub(super) fn new(file: File, path: PathBuf, encoding: Decoding, max_bytes: usize) -> Self {
        Self {
            frames: FrameReader::new(BufReader::with_capacity(64 * 1024, file), max_bytes),
            path,
            encoding,
            bytes: Vec::new(),
        }
    }
}

impl Iterator for LogIterator {
    type Item = Result<Sqllog, ParseError>;

    fn next(&mut self) -> Option<Self::Item> {
        let result = match self.frames.read(&mut self.bytes) {
            Ok(Frame::Record { line_number }) => {
                let encoding = self.encoding.for_record(&self.bytes);
                decode::parse(&mut self.bytes, encoding, line_number)
            }
            Ok(Frame::TooLarge {
                line_number,
                max_bytes,
            }) => Err(ParseError::RecordTooLarge {
                line_number,
                max_bytes,
            }),
            Ok(Frame::End) => return None,
            Err(error) => Err(IoOperation::Read.report(&self.path, error)),
        };
        clear_record(&mut self.bytes);
        Some(result)
    }
}

impl FusedIterator for LogIterator {}
