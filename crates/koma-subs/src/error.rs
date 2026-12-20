//! Parse errors shared by the subtitle format parsers.

/// An error returned when a subtitle input cannot be parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    /// The subtitle input exceeds the 16 MiB text limit.
    #[error("subtitle input is too large")]
    TooLarge,
    /// A subtitle input has content but no statement or cue could be parsed.
    #[error("malformed subtitle at line {line}")]
    Malformed {
        /// One-based line number of the first malformed line.
        line: usize,
    },
    /// A timing line could not be used and no valid cue survived.
    #[error("invalid subtitle timing at line {line}")]
    InvalidTiming {
        /// One-based line number of the first invalid timing line.
        line: usize,
    },
    /// A cue-level time expression was invalid and no valid cue survived.
    #[error("invalid subtitle time at line {line}")]
    InvalidTime {
        /// One-based line number of the first invalid time expression.
        line: usize,
    },
    /// An XML subtitle document is not well formed.
    #[error("invalid XML subtitle document")]
    InvalidXml,
    /// An XML subtitle document uses a DTD, too many nodes or excessive nesting.
    #[error("XML subtitle document exceeds parser limits")]
    XmlLimit,
    /// No frame rate was supplied for a frame-based subtitle format.
    #[error("subtitle frame rate is missing")]
    MissingFrameRate,
    /// The frame rate for a frame-based subtitle format is invalid.
    #[error("subtitle frame rate is invalid")]
    InvalidFrameRate,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_parse_error_has_a_message() {
        let errors = [
            ParseError::TooLarge,
            ParseError::Malformed { line: 1 },
            ParseError::InvalidTiming { line: 2 },
            ParseError::InvalidTime { line: 3 },
            ParseError::InvalidXml,
            ParseError::XmlLimit,
            ParseError::MissingFrameRate,
            ParseError::InvalidFrameRate,
        ];
        for error in errors {
            let message = error.to_string();
            assert!(!message.is_empty());
            assert!(!message.contains('/'));
            assert!(!message.contains('\\'));
        }
    }
}
