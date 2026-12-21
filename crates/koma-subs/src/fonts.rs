//! Bundled subtitle fonts and font-attachment detection for Matroska files.
//!
//! The static Instrument Sans faces ship with Koma because libass 0.17 selects no instance
//! from a variable font (ADR-0052). Matroska attachments are added to libass with
//! `ass_add_font`; [`is_font_attachment`] decides which attachments are fonts.

/// Default subtitle family used by the bundled faces and the ASS `Default` style.
pub const DEFAULT_FAMILY: &str = "Instrument Sans";

/// One static font bundled into the binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundledFont {
    /// Attachment file name passed to libass when the font is loaded.
    pub name: &'static str,
    /// Complete font file bytes.
    pub bytes: &'static [u8],
}

/// The bundled static Instrument Sans faces in Medium, Medium Italic, Bold and Bold Italic
/// order.
pub const BUNDLED_FONTS: [BundledFont; 4] = [
    BundledFont {
        name: "InstrumentSans-Medium.ttf",
        bytes: include_bytes!("../../../assets/fonts/InstrumentSans-Medium.ttf"),
    },
    BundledFont {
        name: "InstrumentSans-MediumItalic.ttf",
        bytes: include_bytes!("../../../assets/fonts/InstrumentSans-MediumItalic.ttf"),
    },
    BundledFont {
        name: "InstrumentSans-Bold.ttf",
        bytes: include_bytes!("../../../assets/fonts/InstrumentSans-Bold.ttf"),
    },
    BundledFont {
        name: "InstrumentSans-BoldItalic.ttf",
        bytes: include_bytes!("../../../assets/fonts/InstrumentSans-BoldItalic.ttf"),
    },
];

// [Verify] V-106: the ten font MIME types below match the IANA font registrations and the
// types real Matroska font attachments carry. Checked 2026-12-21 against the IANA media-type
// registry (`font.csv`: font/collection, font/otf, font/sfnt and font/ttf from RFC 8081), the
// Matroska attachments specification (which also names the legacy application/x-truetype-font,
// application/x-font-ttf, application/vnd.ms-opentype and application/font-sfnt), FFmpeg
// `libavcodec/codec_desc.c` (application/x-truetype-font, application/x-font and
// application/vnd.ms-opentype), MKVToolNix 89.0 NEWS (application/x-font-otf) and mpv's
// `sub/sd_ass.c` list; the list is confirmed, and Task 7 closes the row.
const FONT_MIMES: [&str; 10] = [
    "application/x-truetype-font",
    "application/vnd.ms-opentype",
    "application/x-font-otf",
    "application/x-font-ttf",
    "application/x-font",
    "application/font-sfnt",
    "font/collection",
    "font/otf",
    "font/sfnt",
    "font/ttf",
];

const FONT_EXTENSIONS: [&str; 4] = ["ttf", "ttc", "otf", "otc"];

/// Returns whether a Matroska attachment with `name` and `mime` is a font.
///
/// An empty `name` is never a font, regardless of `mime`. Otherwise the MIME type is matched
/// case-insensitively against the ten known font media types; a present but empty or unmatched
/// MIME type falls through to a case-insensitive match on the extension after the last dot of
/// `name` in `.ttf`, `.ttc`, `.otf` or `.otc`. Case-insensitive matching is Koma's stated
/// choice, and this function allocates no memory.
#[must_use]
pub fn is_font_attachment(name: &str, mime: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if FONT_MIMES
        .iter()
        .any(|known| mime.eq_ignore_ascii_case(known))
    {
        return true;
    }
    let Some((_, extension)) = name.rsplit_once('.') else {
        return false;
    };
    FONT_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_files_have_the_pinned_lengths() {
        let expected = [
            ("InstrumentSans-Medium.ttf", 86_924),
            ("InstrumentSans-MediumItalic.ttf", 88_584),
            ("InstrumentSans-Bold.ttf", 87_272),
            ("InstrumentSans-BoldItalic.ttf", 88_200),
        ];
        assert_eq!(DEFAULT_FAMILY, "Instrument Sans");
        assert_eq!(BUNDLED_FONTS.len(), expected.len());
        for (font, (name, length)) in BUNDLED_FONTS.iter().zip(expected) {
            assert_eq!(font.name, name);
            assert_eq!(font.bytes.len(), length, "length of {name}");
        }
        let license = include_bytes!("../../../assets/fonts/OFL.txt");
        assert!(!license.is_empty());
        let license = std::str::from_utf8(license).unwrap();
        assert!(license.contains("SIL OPEN FONT LICENSE Version 1.1"));
    }

    #[test]
    fn font_attachment_matches_mime_or_extension() {
        assert_eq!(FONT_MIMES.len(), 10);
        for mime in FONT_MIMES {
            assert!(
                is_font_attachment("x.bin", mime),
                "expected MIME match for {mime}"
            );
            let upper = mime.to_ascii_uppercase();
            assert!(
                is_font_attachment("x.bin", &upper),
                "expected case-insensitive MIME match for {upper}"
            );
        }
        for name in ["x.TTF", "x.ttf", "x.otf", "x.ttc", "x.otc", "x.OtF"] {
            assert!(
                is_font_attachment(name, ""),
                "expected extension match for {name}"
            );
        }
        assert!(is_font_attachment("subs.ttf", ""));
        assert!(is_font_attachment("x.bin", "font/collection"));
        assert!(!is_font_attachment("x.bin", "application/x-font-truetype"));
        assert!(!is_font_attachment("movie.mkv", ""));
        assert!(!is_font_attachment("movie.mkv", "image/png"));
        assert!(!is_font_attachment("x.bin", "image/png"));
        assert!(!is_font_attachment("noext", ""));
        assert!(!is_font_attachment("", "font/ttf"));
        assert!(!is_font_attachment("", ""));
    }
}
