//! Encoding and line boundaries shared by the live tail and the CLI.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl LogEncoding {
    pub fn detect(prefix: &[u8]) -> Self {
        if prefix.starts_with(&[0xff, 0xfe]) {
            return Self::Utf16Le;
        }
        if prefix.starts_with(&[0xfe, 0xff]) {
            return Self::Utf16Be;
        }
        // EVE headers are mostly ASCII. Detect BOM-less UTF-16 only when
        // several consecutive ASCII code units provide strong evidence.
        let pairs = prefix.chunks_exact(2).take(16);
        let mut le = 0;
        let mut be = 0;
        for pair in pairs {
            if pair[0].is_ascii() && pair[0] != 0 && pair[1] == 0 { le += 1; }
            if pair[1].is_ascii() && pair[1] != 0 && pair[0] == 0 { be += 1; }
        }
        if le >= 4 && be == 0 { Self::Utf16Le }
        else if be >= 4 && le == 0 { Self::Utf16Be }
        else { Self::Utf8 }
    }

    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_owned(),
            Self::Utf16Le | Self::Utf16Be => {
                let units: Vec<u16> = bytes.chunks_exact(2).map(|p| {
                    let pair = [p[0], p[1]];
                    if self == Self::Utf16Le { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) }
                }).collect();
                String::from_utf16_lossy(&units).trim_start_matches('\u{feff}').to_owned()
            }
        }
    }

    /// Byte offset immediately after the final complete newline.
    pub fn complete_line_end(self, bytes: &[u8]) -> Option<usize> {
        match self {
            Self::Utf8 => bytes.iter().rposition(|b| *b == b'\n').map(|i| i + 1),
            Self::Utf16Le | Self::Utf16Be => {
                let newline = if self == Self::Utf16Le { [10, 0] } else { [0, 10] };
                bytes.chunks_exact(2).enumerate()
                    .filter(|(_, p)| *p == newline.as_slice())
                    .last().map(|(i, _)| (i + 1) * 2)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodings_and_split_newlines() {
        let le = [0xff, 0xfe, b'A', 0, 10, 0, b'B', 0];
        let be = [0xfe, 0xff, 0, b'A', 0, 10, 0, b'B'];
        for (enc, data) in [(LogEncoding::Utf16Le, le), (LogEncoding::Utf16Be, be)] {
            assert_eq!(LogEncoding::detect(&data), enc);
            assert_eq!(enc.decode(&data), "A\nB");
            assert_eq!(enc.complete_line_end(&data[..5]), None);
            assert_eq!(enc.complete_line_end(&data), Some(6));
        }
        assert_eq!(LogEncoding::detect(b"\xef\xbb\xbfabc"), LogEncoding::Utf8);
        assert_eq!(LogEncoding::Utf8.decode(b"\xef\xbb\xbfabc"), "abc");
    }
}
