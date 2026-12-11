//! Bounded text taken from file metadata.

/// The longest language tag kept, in bytes.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 10"))]
pub(crate) const LANGUAGE_MAX: usize = 32;

/// The longest title kept, in bytes.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 10"))]
pub(crate) const TITLE_MAX: usize = 1024;

/// Lossy UTF-8 text of `bytes`, at most `max` bytes long and cut at a character boundary. Only the first
/// `max + 4` bytes are read, so a huge value costs no more than a small one.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Task 10"))]
pub(crate) fn bounded_text(bytes: &[u8], max: usize) -> String {
    let head = &bytes[..bytes.len().min(max.saturating_add(4))];
    let mut text = String::from_utf8_lossy(head).into_owned();
    text.truncate(text.floor_char_boundary(max));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_cut_at_a_character() {
        assert_eq!(bounded_text(b"eng", LANGUAGE_MAX), "eng");
        let umlauts = "ä".repeat(20);
        assert_eq!(
            bounded_text(umlauts.as_bytes(), LANGUAGE_MAX),
            "ä".repeat(16)
        );
        assert_eq!(bounded_text(umlauts.as_bytes(), 31), "ä".repeat(15));
        assert_eq!(bounded_text(&[b'x'; 2000], TITLE_MAX), "x".repeat(1024));
        assert_eq!(bounded_text(b"a\xffb", LANGUAGE_MAX), "a\u{FFFD}b");
        assert_eq!(bounded_text(b"", LANGUAGE_MAX), "");
    }
}
