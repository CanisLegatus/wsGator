use std::io::{self, Read};

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureIssue {
    TruncatedHeader,
    TruncatedPayload,
    InvalidCompressionFlag,
}

/// Totals for complete envelopes. Counters saturate at `u64::MAX`.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct CaptureReport {
    pub messages: u64,
    pub compressed_messages: u64,
    /// Payload bytes as stored, excluding the five-byte headers.
    pub payload_bytes: u64,
    pub issue: Option<CaptureIssue>,
}

/// Analyze a saved sequence of gRPC envelopes from a byte slice or reader.
/// Stops at the first framing issue and returns totals for the preceding envelopes.
/// Reads payloads into a fixed-size scratch buffer and propagates other I/O errors.
pub fn analyze_capture(mut reader: impl Read) -> io::Result<CaptureReport> {
    let mut report = CaptureReport::default();
    let mut header = [0; 5];
    let mut scratch = [0; 8192];

    loop {
        if !read_complete(&mut reader, &mut header[..1])? {
            return Ok(report);
        }
        if !read_complete(&mut reader, &mut header[1..])? {
            report.issue = Some(CaptureIssue::TruncatedHeader);
            return Ok(report);
        }

        let [flag, length @ ..] = header;
        if flag > 1 {
            report.issue = Some(CaptureIssue::InvalidCompressionFlag);
            return Ok(report);
        }

        let length = u32::from_be_bytes(length);
        let mut remaining = length;
        while remaining > 0 {
            let chunk = remaining.min(scratch.len() as u32);
            if !read_complete(&mut reader, &mut scratch[..chunk as usize])? {
                report.issue = Some(CaptureIssue::TruncatedPayload);
                return Ok(report);
            }
            remaining -= chunk;
        }

        report.messages = report.messages.saturating_add(1);
        report.compressed_messages = report.compressed_messages.saturating_add(u64::from(flag));
        report.payload_bytes = report.payload_bytes.saturating_add(u64::from(length));
    }
}

fn read_complete(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<bool> {
    match reader.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_ends_at_an_envelope_boundary() {
        assert_eq!(analyze_capture(&[][..]).unwrap(), CaptureReport::default());
    }

    #[test]
    fn counts_complete_envelopes_with_short_reads() {
        struct ShortReads<'a>(&'a [u8]);

        impl Read for ShortReads<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                let len = buffer.len().min(3);
                self.0.read(&mut buffer[..len])
            }
        }

        let mut bytes = vec![0, 0, 0, 0, 0, 1, 0, 0, 0x20, 1];
        bytes.resize(bytes.len() + 8193, 0xff);
        bytes.extend_from_slice(&[0, 0, 0, 0, 2, 0xab, 0xcd]);
        let report = analyze_capture(ShortReads(&bytes)).unwrap();
        assert_eq!(report.messages, 3);
        assert_eq!(report.compressed_messages, 1);
        assert_eq!(report.payload_bytes, 8195);
        assert_eq!(report.issue, None);
    }

    #[test]
    fn reports_framing_issues_after_the_complete_prefix() {
        for (suffix, issue) in [
            (&[2, 0, 0][..], CaptureIssue::TruncatedHeader),
            (
                &[1, 0xff, 0xff, 0xff, 0xff, 7],
                CaptureIssue::TruncatedPayload,
            ),
            (
                &[2, 0, 0, 0, 0, 0, 0, 0, 0, 0],
                CaptureIssue::InvalidCompressionFlag,
            ),
        ] {
            let reader = (&[0, 0, 0, 0, 1, 42][..]).chain(suffix);
            let report = analyze_capture(reader).unwrap();
            assert_eq!(report.messages, 1);
            assert_eq!(report.compressed_messages, 0);
            assert_eq!(report.payload_bytes, 1);
            assert_eq!(report.issue, Some(issue));
        }
    }

    #[test]
    fn serializes_fixed_issue_names_and_aggregates() {
        let report = analyze_capture(&[2, 0, 0, 0, 0][..]).unwrap();
        assert_eq!(
            serde_json::to_value(report).unwrap(),
            serde_json::json!({
                "messages": 0,
                "compressed_messages": 0,
                "payload_bytes": 0,
                "issue": "invalid_compression_flag"
            })
        );
    }

    #[test]
    fn propagates_reader_errors() {
        struct FailingReader;

        impl Read for FailingReader {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }

        let error = analyze_capture(FailingReader).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}
