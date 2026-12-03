use std::io::{self, BufRead};

/// Aggregate statistics for a saved SSE capture. Counters saturate at `u64::MAX`.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct CaptureReport {
    pub events: u64,
    pub default_events: u64,
    /// Events whose final `event` value is nonempty, including explicit `message`.
    pub named_events: u64,
    pub comments: u64,
    /// Complete `retry` lines with a nonempty value consisting of ASCII digits.
    pub valid_retry_directives: u64,
    /// A nonblank line or fragment followed by EOF before a blank line.
    pub incomplete_block: bool,
    /// UTF-8 bytes of dispatched event data, including LF between data lines.
    pub data_bytes: u64,
}

/// Read an SSE capture to EOF using constant additional memory.
/// Invalid UTF-8 in data is counted as UTF-8-encoded replacement characters.
pub fn analyze_capture(mut reader: impl BufRead) -> io::Result<CaptureReport> {
    const BOM: &[u8] = b"\xef\xbb\xbf";
    let mut parser = Parser::default();
    let mut bom_prefix = Some(0);

    loop {
        let buffer = match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if buffer.is_empty() {
            parser.report.incomplete_block |= bom_prefix.unwrap_or(0) != 0;
            return Ok(parser.report);
        }

        for &byte in buffer {
            if let Some(matched) = bom_prefix {
                if byte == BOM[matched] {
                    let matched = matched + 1;
                    bom_prefix = (matched < BOM.len()).then_some(matched);
                    continue;
                }
                for &prefix_byte in &BOM[..matched] {
                    parser.push(prefix_byte);
                }
                bom_prefix = None;
            }
            parser.push(byte);
        }
        let consumed = buffer.len();
        reader.consume(consumed);
    }
}

#[derive(Default)]
struct Parser {
    report: CaptureReport,
    line: Line,
    skip_lf: bool,
    named: bool,
    data_bytes: Option<u64>,
}

#[derive(Clone, Copy)]
enum Field {
    Data,
    Event,
    Retry,
}

impl Field {
    fn name(self) -> &'static [u8] {
        match self {
            Self::Data => b"data",
            Self::Event => b"event",
            Self::Retry => b"retry",
        }
    }
}

#[derive(Default)]
enum Line {
    #[default]
    Start,
    Name(Field, usize),
    BeforeValue(Field),
    Data(Utf8Width),
    Event,
    Retry(bool),
    Comment,
    Ignored,
}

impl Parser {
    fn push(&mut self, byte: u8) {
        let after_cr = std::mem::replace(&mut self.skip_lf, byte == b'\r');
        if after_cr && byte == b'\n' {
            return;
        }
        if matches!(byte, b'\r' | b'\n') {
            self.end_line();
            return;
        }
        self.report.incomplete_block = true;

        let line = std::mem::take(&mut self.line);
        let line = match line {
            Line::BeforeValue(field) => {
                let value = self.start_value(field);
                if byte == b' ' {
                    self.line = value;
                    return;
                }
                value
            }
            line => line,
        };

        self.line = match line {
            Line::Start => match byte {
                b':' => Line::Comment,
                b'd' => Line::Name(Field::Data, 1),
                b'e' => Line::Name(Field::Event, 1),
                b'r' => Line::Name(Field::Retry, 1),
                _ => Line::Ignored,
            },
            Line::Name(field, matched) => match field.name().get(matched) {
                Some(&expected) if byte == expected => Line::Name(field, matched + 1),
                None if byte == b':' => Line::BeforeValue(field),
                _ => Line::Ignored,
            },
            Line::Data(mut utf8) => {
                self.add_data_bytes(utf8.push(byte));
                Line::Data(utf8)
            }
            Line::Event => {
                self.named = true;
                Line::Ignored
            }
            Line::Retry(_) if byte.is_ascii_digit() => Line::Retry(true),
            Line::Retry(_) => Line::Ignored,
            line => line,
        };
    }

    fn start_value(&mut self, field: Field) -> Line {
        match field {
            Field::Data => {
                self.add_data_bytes(u64::from(self.data_bytes.is_some()));
                Line::Data(Utf8Width::default())
            }
            Field::Event => {
                self.named = false;
                Line::Event
            }
            Field::Retry => Line::Retry(false),
        }
    }

    fn add_data_bytes(&mut self, bytes: u64) {
        self.data_bytes = Some(self.data_bytes.unwrap_or(0).saturating_add(bytes));
    }

    fn end_line(&mut self) {
        let line = std::mem::take(&mut self.line);
        let line = match line {
            Line::BeforeValue(field) => self.start_value(field),
            Line::Name(field, matched) if matched == field.name().len() => self.start_value(field),
            line => line,
        };
        match line {
            Line::Start => self.end_block(),
            Line::Comment => self.report.comments = self.report.comments.saturating_add(1),
            Line::Retry(true) => {
                let count = &mut self.report.valid_retry_directives;
                *count = count.saturating_add(1);
            }
            Line::Data(utf8) if utf8.remaining != 0 => self.add_data_bytes(3),
            _ => {}
        }
    }

    fn end_block(&mut self) {
        if let Some(bytes) = self.data_bytes.take() {
            self.report.events = self.report.events.saturating_add(1);
            let count = if self.named {
                &mut self.report.named_events
            } else {
                &mut self.report.default_events
            };
            *count = count.saturating_add(1);
            self.report.data_bytes = self.report.data_bytes.saturating_add(bytes);
        }
        self.named = false;
        self.report.incomplete_block = false;
    }
}

/// Count decoded UTF-8 bytes without keeping the bytes of a partial code point.
#[derive(Default)]
struct Utf8Width {
    width: u8,
    remaining: u8,
    lower: u8,
    upper: u8,
}

impl Utf8Width {
    fn push(&mut self, byte: u8) -> u64 {
        let mut replacement = 0;
        if self.remaining != 0 {
            if (self.lower..=self.upper).contains(&byte) {
                self.remaining -= 1;
                self.lower = 0x80;
                self.upper = 0xbf;
                return if self.remaining == 0 {
                    u64::from(self.width)
                } else {
                    0
                };
            }
            // Replace the invalid prefix, then read the offending byte again.
            self.remaining = 0;
            replacement = 3;
        }

        let (width, lower, upper) = match byte {
            0x00..=0x7f => return replacement + 1,
            0xc2..=0xdf => (2, 0x80, 0xbf),
            0xe0 => (3, 0xa0, 0xbf),
            0xe1..=0xec | 0xee..=0xef => (3, 0x80, 0xbf),
            0xed => (3, 0x80, 0x9f),
            0xf0 => (4, 0x90, 0xbf),
            0xf1..=0xf3 => (4, 0x80, 0xbf),
            0xf4 => (4, 0x80, 0x8f),
            _ => return replacement + 3,
        };
        self.width = width;
        self.remaining = width - 1;
        self.lower = lower;
        self.upper = upper;
        replacement
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptureReport, analyze_capture};
    use std::io::{self, BufReader, Read};

    fn analyze(input: &[u8]) -> CaptureReport {
        analyze_capture(BufReader::with_capacity(1, input)).unwrap()
    }

    #[test]
    fn dispatches_on_mixed_line_endings_with_one_leading_bom() {
        let input = "\u{feff}: heartbeat\r\nevent: custom\rdata: one\r\ndata:  é\n\r\n\
                     data\r\r\u{feff}data: ignored\n\n";
        assert_eq!(
            analyze(input.as_bytes()),
            CaptureReport {
                events: 2,
                default_events: 1,
                named_events: 1,
                comments: 1,
                data_bytes: 7,
                ..CaptureReport::default()
            }
        );
    }

    #[test]
    fn uses_final_event_value_and_requires_a_data_field() {
        let input = b"event: missing-data\nid: example\n\n\
                      event: custom\nevent:\ndata\ndata:\n\n\
                      event: message\ndata: a:b\n\n\
                      event: \ndatax: ignored\nData: ignored\ndata: \n\n\
                      event:\ndata: z\nevent: later\n\n";
        let report = analyze(input);
        assert_eq!(
            (report.events, report.default_events, report.named_events),
            (4, 2, 2)
        );
        assert_eq!(report.data_bytes, 5);
    }

    #[test]
    fn counts_complete_comments_and_ascii_decimal_retry_lines() {
        let input = b":\nretry:0\nretry: 000\nretry: 99999999999999999999999999999999\n\
                      retry:\nretry\nretry:  1\nretry: +1\nretry: 1 \nretry:\t1\n\
                      retry: \xd9\xa1\nRetry: 2\n retry: 2\n\n: tail\rretry: 5\rretry: 6";
        let report = analyze(input);
        assert_eq!((report.comments, report.valid_retry_directives), (2, 4));
        assert_eq!(report.events, 0);
        assert!(report.incomplete_block);
    }

    #[test]
    fn discards_unterminated_events_and_detects_other_unfinished_blocks() {
        for input in [
            &b"data: partial"[..],
            b"data: partial\n",
            b"data: partial\r\n",
            b"unknown\n",
            b": comment\r",
            b": fragment",
            b"\xef\xbb",
        ] {
            let report = analyze(input);
            assert!(report.incomplete_block);
            assert_eq!((report.events, report.data_bytes), (0, 0));
        }
        assert_eq!(analyze(b""), CaptureReport::default());
        assert_eq!(analyze(b"\xef\xbb\xbf"), CaptureReport::default());
        assert_eq!(analyze(b"\r\n\n\r"), CaptureReport::default());
        let report = analyze(b"data: yes\r\n\r\ndata: partial\r\n");
        assert_eq!((report.events, report.data_bytes), (1, 3));
        assert!(report.incomplete_block);
    }

    #[test]
    fn counts_decoded_utf8_width_without_collecting_lines() {
        for value in [
            &b"\xf0\x9f\x99\x82"[..],
            b"\xef\xbb\xbf\x00",
            b"\xf0\x9f",
            b"\xe2\x82A",
            b"\xed\xa0\x80",
            b"\xf4\x90\x80\x80",
            b"\xc0\xaf\x80\xff",
        ] {
            let input = [&b"data:"[..], value, b"\r\n\r\n"].concat();
            assert_eq!(
                analyze(&input).data_bytes,
                String::from_utf8_lossy(value).len() as u64
            );
        }

        let size = 1024 * 1024;
        let input = (&b"data:"[..])
            .chain(io::repeat(b'x').take(size))
            .chain(&b"\n\n"[..]);
        let report = analyze_capture(BufReader::with_capacity(7, input)).unwrap();
        assert_eq!((report.events, report.data_bytes), (1, size));
    }

    #[test]
    fn retries_interrupted_reads_and_returns_other_io_errors() {
        struct Broken(bool);

        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                let kind = if std::mem::replace(&mut self.0, false) {
                    io::ErrorKind::Interrupted
                } else {
                    io::ErrorKind::InvalidData
                };
                Err(kind.into())
            }
        }

        let error = analyze_capture(BufReader::new(Broken(true))).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
