use std::io::{self, BufReader, Read};

use crate::parser::framing::{Frame, FrameReader, PREFIX_LEN};

const TS: &str = "2025-08-12 10:57:09.548";

#[test]
fn split_quotes_comments_and_record_headers_at_every_offset() {
    let first = format!(
        "{TS} (EP[0]) SELECT 'a''b\r\n{TS} c', \"col\"\"umn\n{TS} d\" -- '\n/*\n{TS} e\n*/"
    );
    let bad = format!("{TS} missing metadata");
    let last = format!("{TS} (appname:test) SELECT 2");
    let data = format!("\r\n{first}\r\n{bad}\n{last}");

    for capacity in 1..=2 * PREFIX_LEN {
        let input = BufReader::with_capacity(capacity, data.as_bytes());
        let mut reader = FrameReader::new(input, first.len());
        let mut bytes = Vec::new();
        for (line, expected) in [(2, &first), (8, &bad), (9, &last)] {
            let Frame::Record { line_number } = reader.read(&mut bytes).unwrap() else {
                panic!("missing record at line {line}, capacity {capacity}");
            };
            assert_eq!(line_number, line);
            assert_eq!(bytes, expected.as_bytes(), "capacity {capacity}");
            bytes.clear();
        }
        assert!(matches!(reader.read(&mut bytes), Ok(Frame::End)));
    }
}

#[test]
fn oversized_record_recovers_at_a_timestamp_even_without_known_metadata() {
    let good = format!("{TS} (appname:job) SELECT 2");
    let data = format!("{TS} () {}\n{TS} (continued)\n{good}\r\n", "x".repeat(1024));
    let mut reader = FrameReader::new(BufReader::with_capacity(1, data.as_bytes()), good.len());
    let mut bytes = Vec::new();
    assert!(matches!(
        reader.read(&mut bytes),
        Ok(Frame::TooLarge { line_number: 1, max_bytes }) if max_bytes == good.len()
    ));
    assert!(bytes.is_empty());
    assert!(matches!(
        reader.read(&mut bytes),
        Ok(Frame::Record { line_number: 2 })
    ));
    assert_eq!(bytes, format!("{TS} (continued)").as_bytes());
    assert!(matches!(
        reader.read(&mut bytes),
        Ok(Frame::Record { line_number: 3 })
    ));
    assert_eq!(bytes, good.as_bytes());
}

#[test]
fn interrupted_reads_preserve_partial_records() {
    struct Interrupting<'a>(&'a [u8], bool);

    impl Read for Interrupting<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.1 = !self.1;
            if self.1 {
                return Err(io::ErrorKind::Interrupted.into());
            }
            self.0.read(buf)
        }
    }

    let raw = format!("{TS} (user:alice) SELECT {}\nFROM t", "x".repeat(128));
    let input = BufReader::with_capacity(5, Interrupting(raw.as_bytes(), false));
    let mut reader = FrameReader::new(input, usize::MAX);
    let mut bytes = Vec::new();
    assert!(matches!(
        reader.read(&mut bytes),
        Ok(Frame::Record { line_number: 1 })
    ));
    assert_eq!(bytes, raw.as_bytes());
}

#[test]
fn terminal_read_error_is_reported_once() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::Other.into())
        }
    }

    let mut reader = FrameReader::new(BufReader::new(Broken), usize::MAX);
    let mut bytes = Vec::new();
    assert!(reader.read(&mut bytes).is_err());
    assert!(matches!(reader.read(&mut bytes), Ok(Frame::End)));
}
