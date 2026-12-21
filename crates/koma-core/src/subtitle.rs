//! Subtitle style settings shared by the player, the interface and `koma-subs`.

/// Size of plain-text subtitles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubtitleSize {
    /// Small subtitles, 24 logical px in the `type-subtitle` token.
    Small,
    /// Medium subtitles, 32 logical px in the `type-subtitle` token.
    Medium,
    /// Large subtitles, 42 logical px in the `type-subtitle` token.
    Large,
}

/// Colour of plain-text subtitles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubtitleColour {
    /// White subtitles.
    White,
    /// Yellow subtitles.
    Yellow,
}

/// Background style of plain-text subtitles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SubtitleBackground {
    /// A dark outline outside the glyphs.
    Outline,
    /// A dark box behind the text.
    Box,
}

/// Style settings for non-ASS subtitles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextStyle {
    /// The subtitle size.
    pub size: SubtitleSize,
    /// The subtitle text colour.
    pub colour: SubtitleColour,
    /// The subtitle background style.
    pub background: SubtitleBackground,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            size: SubtitleSize::Medium,
            colour: SubtitleColour::White,
            background: SubtitleBackground::Outline,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn text_style_default_is_medium_white_outline() {
        assert_eq!(
            TextStyle::default(),
            TextStyle {
                size: SubtitleSize::Medium,
                colour: SubtitleColour::White,
                background: SubtitleBackground::Outline,
            }
        );
    }

    #[test]
    fn subtitle_settings_are_copy_comparable_and_hashable() {
        let style = TextStyle::default();
        let copied = style;
        assert_eq!(style, copied);
        let mut set = HashSet::new();
        set.insert(style);
        assert!(set.contains(&copied));

        let small = TextStyle {
            size: SubtitleSize::Small,
            ..style
        };
        let large = TextStyle {
            size: SubtitleSize::Large,
            ..style
        };
        let yellow = TextStyle {
            colour: SubtitleColour::Yellow,
            ..style
        };
        let boxed = TextStyle {
            background: SubtitleBackground::Box,
            ..style
        };
        assert_ne!(style, small);
        assert_ne!(style, large);
        assert_ne!(small, large);
        assert_ne!(style, yellow);
        assert_ne!(style, boxed);
        assert_ne!(small, yellow);
        assert_ne!(small, boxed);
        assert_ne!(yellow, boxed);

        set.insert(large);
        assert_eq!(set.len(), 2);
        assert!(set.contains(&copied));
        assert!(set.contains(&large));
    }
}
