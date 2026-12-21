//! Subtitle style constants and helpers derived from the design tokens.
//!
//! Every colour, size, stroke width and alpha used by the ASS writer lives here. The constants
//! follow `docs/design/theme-tokens.md` and the mock-up, and the tests check them against those
//! documents.
//!
//! [Verify] V-97: the subtitle style tokens (`subtitle-white` #FFFFFF, `subtitle-yellow` #FFE27A,
//! `subtitle-outline` #000000 @ 85%, `subtitle-box` #0C0609 @ 75%, 5 px outline, 24/32/42 em at
//! the 1080-line reference) read well over real video; resolved by the owner's visual check in
//! phase 1 step 6d/11.
//!
//! [Verify] V-101: libass 0.17.5 sizes `Fontsize` by OS/2 win ascent+descent (GDI metrics) and
//! `fontsize_for_em` matches the em size in the round-trip render test (`H` against
//! `OS/2.sCapHeight × em_px`); resolved by Task 5's measurement; record the measured ratio
//! (expected 1.336) and close with date.

use koma_core::{SubtitleBackground, SubtitleColour, SubtitleSize, TextStyle};

/// Width of the ASS script resolution, from the reference player size (spec §6.5).
pub const PLAY_RES_X: u32 = 1920;

/// Height of the ASS script resolution, from the reference player size (spec §6.5).
pub const PLAY_RES_Y: u32 = 1080;

/// Height of the reference video rectangle in lines: subtitle sizes scale from a 1080-line
/// picture (spec §6.5 and §12).
pub const REFERENCE_HEIGHT: u32 = 1080;

/// Bundled subtitle face in the `type-subtitle` token (spec §6.5).
pub const FONT_NAME: &str = "Instrument Sans";

/// Small subtitle size in em from `type-subtitle` (24 logical px at the reference height).
pub const SIZE_SMALL: u32 = 24;

/// Medium subtitle size in em from `type-subtitle` (32 logical px at the reference height).
pub const SIZE_MEDIUM: u32 = 32;

/// Large subtitle size in em from `type-subtitle` (42 logical px at the reference height).
pub const SIZE_LARGE: u32 = 42;

/// Outside stroke width in pixels at the reference height, from the `type-subtitle` row.
pub const OUTLINE_WIDTH: u32 = 5;

/// Left and right page inset in pixels, from the theme token `page-inset` (48).
pub const MARGIN_HORIZONTAL: u32 = 48;

/// Bottom subtitle margin in pixels at the reference height, from the mock-up rule
/// `.player.idle .cue{bottom:80px}`.
pub const MARGIN_VERTICAL: u32 = 80;

/// White subtitle text colour from the `subtitle-white` token (#FFFFFF).
pub const WHITE: (u8, u8, u8) = (255, 255, 255);

/// Yellow subtitle text colour from the `subtitle-yellow` token (#FFE27A).
pub const YELLOW: (u8, u8, u8) = (255, 226, 122);

/// Outline subtitle stroke colour from the `subtitle-outline` token (#000000).
pub const OUTLINE_COLOUR: (u8, u8, u8) = (0, 0, 0);

/// ASS alpha byte for the outline stroke: 85 % opacity, that is 15 % transparency.
pub const OUTLINE_ALPHA: u8 = 0x26;

/// Background box colour from the `subtitle-box` token (#0C0609).
pub const BOX_COLOUR: (u8, u8, u8) = (12, 6, 9);

/// ASS alpha byte for the background box: 75 % opacity, that is 25 % transparency.
pub const BOX_ALPHA: u8 = 0x40;

/// Units per em of the bundled Instrument Sans Medium face (`head.unitsPerEm`).
pub const UNITS_PER_EM: u16 = 1_000;

/// Windows ascent of the bundled Instrument Sans Medium face (`OS/2.usWinAscent`).
pub const WIN_ASCENT: u16 = 986;

/// Windows descent of the bundled Instrument Sans Medium face (`OS/2.usWinDescent`).
pub const WIN_DESCENT: u16 = 350;

const BORDER_STYLE_OUTLINE: u8 = 1;
const BORDER_STYLE_BOX: u8 = 3;

/// Converts an em size to the ASS `Fontsize` libass uses for the bundled face.
#[must_use]
pub fn fontsize_for_em(em: f32) -> f32 {
    em * (f32::from(WIN_ASCENT) + f32::from(WIN_DESCENT)) / f32::from(UNITS_PER_EM)
}

/// Returns the ASS `Fontsize` for `style` in points at the reference height, converting the
/// theme size in em with the bundled face's win ascent plus descent (V-101).
pub(crate) fn size_points(style: TextStyle) -> u32 {
    let em = match style.size {
        SubtitleSize::Small => SIZE_SMALL,
        SubtitleSize::Medium => SIZE_MEDIUM,
        SubtitleSize::Large => SIZE_LARGE,
    };
    (em * (u32::from(WIN_ASCENT) + u32::from(WIN_DESCENT)) + u32::from(UNITS_PER_EM) / 2)
        / u32::from(UNITS_PER_EM)
}

/// Returns the sRGB text colour for `style`.
pub(crate) fn colour_rgb(style: TextStyle) -> (u8, u8, u8) {
    match style.colour {
        SubtitleColour::White => WHITE,
        SubtitleColour::Yellow => YELLOW,
    }
}

/// Returns the ASS `BorderStyle`, outline or box colour, and ASS alpha byte for `style`.
pub(crate) fn background_style(style: TextStyle) -> (u8, (u8, u8, u8), u8) {
    match style.background {
        SubtitleBackground::Outline => (BORDER_STYLE_OUTLINE, OUTLINE_COLOUR, OUTLINE_ALPHA),
        SubtitleBackground::Box => (BORDER_STYLE_BOX, BOX_COLOUR, BOX_ALPHA),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::{SubtitleBackground, SubtitleColour, SubtitleSize, TextStyle};

    fn line_with<'a>(document: &'a str, needle: &str) -> &'a str {
        document.lines().find(|line| line.contains(needle)).unwrap()
    }

    fn alpha_from_percent(percent: u16) -> u8 {
        let transparency = (100 - percent) * 255 + 50;
        u8::try_from(transparency / 100).unwrap()
    }

    #[test]
    fn style_constants_match_theme_tokens() {
        let tokens = include_str!("../../../docs/design/theme-tokens.md");
        let css = include_str!("../../../docs/design/mockup/app.css");

        for (token, value) in [
            ("subtitle-white", "#FFFFFF"),
            ("subtitle-yellow", "#FFE27A"),
            ("subtitle-outline", "#000000 @ 85%"),
            ("subtitle-box", "#0C0609 @ 75%"),
        ] {
            let row = line_with(tokens, &format!("| `{token}` |"));
            assert!(
                row.contains(&format!("| {value} |")),
                "row for {token}: {row}"
            );
            assert!(
                row.contains(&format!("`--{token}`")),
                "row for {token}: {row}"
            );
        }

        let subtitle_type = line_with(tokens, "| `type-subtitle` |");
        for expected in [
            "24 / 32 / 42",
            "5 px outside stroke",
            "1080-line",
            "subtitle-box",
        ] {
            assert!(
                subtitle_type.contains(expected),
                "type-subtitle row: {subtitle_type}"
            );
        }
        let page_inset = line_with(tokens, "| `page-inset` |");
        assert!(
            page_inset.contains("| 48 |"),
            "page-inset row: {page_inset}"
        );

        for expected in [
            ".player.idle .cue{bottom:80px}",
            "--subtitle-white:#FFFFFF",
            "--subtitle-yellow:#FFE27A",
            "--subtitle-outline:rgba(0,0,0,.85)",
            "--subtitle-box:rgba(12,6,9,.75)",
        ] {
            assert!(css.contains(expected), "missing CSS: {expected}");
        }
        let cue_rule = line_with(css, ".cue span{");
        assert!(!cue_rule.contains("color:#fff"), "cue rule: {cue_rule}");
        assert!(
            cue_rule.contains("color:var(--subtitle-white)"),
            "cue rule: {cue_rule}"
        );
        assert!(
            cue_rule.contains("-webkit-text-stroke:5px var(--subtitle-outline)"),
            "cue rule: {cue_rule}"
        );

        assert_eq!(FONT_NAME, "Instrument Sans");
        assert_eq!(PLAY_RES_X, 1920);
        assert_eq!(PLAY_RES_Y, 1080);
        assert_eq!(REFERENCE_HEIGHT, 1080);
        assert_eq!((SIZE_SMALL, SIZE_MEDIUM, SIZE_LARGE), (24, 32, 42));
        assert_eq!(OUTLINE_WIDTH, 5);
        assert_eq!((MARGIN_HORIZONTAL, MARGIN_VERTICAL), (48, 80));
        assert_eq!(WHITE, (255, 255, 255));
        assert_eq!(YELLOW, (255, 226, 122));
        assert_eq!(OUTLINE_COLOUR, (0, 0, 0));
        assert_eq!(BOX_COLOUR, (12, 6, 9));
        assert_eq!(OUTLINE_ALPHA, alpha_from_percent(85));
        assert_eq!(BOX_ALPHA, alpha_from_percent(75));
    }

    #[test]
    fn size_points_maps_small_medium_large() {
        for (size, expected) in [
            (SubtitleSize::Small, 32),
            (SubtitleSize::Medium, 43),
            (SubtitleSize::Large, 56),
        ] {
            let style = TextStyle {
                size,
                ..TextStyle::default()
            };
            assert_eq!(size_points(style), expected);
        }
    }

    #[test]
    fn fontsize_for_em_uses_the_bundled_face_metrics() {
        let font = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/fonts/InstrumentSans-Medium.ttf"
        ));
        let num_tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let table_offset = |tag: &[u8; 4]| -> usize {
            let record = (0..num_tables)
                .map(|index| 12 + index * 16)
                .find(|&offset| &font[offset..offset + 4] == tag)
                .unwrap();
            let offset = u32::from_be_bytes([
                font[record + 8],
                font[record + 9],
                font[record + 10],
                font[record + 11],
            ]);
            usize::try_from(offset).unwrap()
        };
        let head = table_offset(b"head");
        let units_per_em = u16::from_be_bytes([font[head + 18], font[head + 19]]);
        let os2 = table_offset(b"OS/2");
        let win_ascent = u16::from_be_bytes([font[os2 + 74], font[os2 + 75]]);
        let win_descent = u16::from_be_bytes([font[os2 + 76], font[os2 + 77]]);
        assert_eq!(
            (units_per_em, win_ascent, win_descent),
            (UNITS_PER_EM, WIN_ASCENT, WIN_DESCENT)
        );
        assert_eq!((UNITS_PER_EM, WIN_ASCENT, WIN_DESCENT), (1_000, 986, 350));

        let expected = 32.0 * 1.336;
        assert!((fontsize_for_em(32.0) - expected).abs() < 1e-4);

        for (size, em, expected_points) in [
            (SubtitleSize::Small, SIZE_SMALL, 32),
            (SubtitleSize::Medium, SIZE_MEDIUM, 43),
            (SubtitleSize::Large, SIZE_LARGE, 56),
        ] {
            let style = TextStyle {
                size,
                ..TextStyle::default()
            };
            assert_eq!(size_points(style), expected_points, "{em} em");
        }
        assert_eq!((SIZE_SMALL, SIZE_MEDIUM, SIZE_LARGE), (24, 32, 42));
    }

    #[test]
    fn colour_rgb_maps_white_and_yellow() {
        let white = TextStyle {
            colour: SubtitleColour::White,
            ..TextStyle::default()
        };
        let yellow = TextStyle {
            colour: SubtitleColour::Yellow,
            ..TextStyle::default()
        };
        assert_eq!(colour_rgb(white), WHITE);
        assert_eq!(colour_rgb(yellow), YELLOW);
    }

    #[test]
    fn background_style_maps_outline_and_box() {
        let outline = TextStyle {
            background: SubtitleBackground::Outline,
            ..TextStyle::default()
        };
        let boxed = TextStyle {
            background: SubtitleBackground::Box,
            ..TextStyle::default()
        };
        assert_eq!(
            background_style(outline),
            (1, OUTLINE_COLOUR, OUTLINE_ALPHA)
        );
        assert_eq!(background_style(boxed), (3, BOX_COLOUR, BOX_ALPHA));
    }

    #[test]
    fn mockup_app_js_uses_subtitle_tokens() {
        let js = include_str!("../../../docs/design/mockup/app.js");
        for expected in [
            "var(--subtitle-yellow)",
            "var(--subtitle-white)",
            "var(--subtitle-box)",
            "padding = prefs.subBox ? '5px' : '0'",
            "5px var(--subtitle-outline)",
        ] {
            assert!(js.contains(expected), "missing JS: {expected}");
        }
        for forbidden in ["#FFE27A", "'#fff'", "rgba(0,0,0,.85)", "rgba(0,0,0,.6)"] {
            assert!(
                !js.contains(forbidden),
                "unexpected JS literal: {forbidden}"
            );
        }
    }
}
