//! The window buttons Koma draws: their order, their style and their room in the top bar (ADR-0020).
#![forbid(unsafe_code)]

/// A button that acts on the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    /// Minimises the window.
    Minimise,
    /// Maximises the window or restores it.
    Maximise,
    /// Closes the window.
    Close,
}

/// The buttons from left to right, from the desktop's setting, such as `:minimize,maximize,close`. All are drawn at
/// the right, also those that the setting puts left of the colon (UI spec §1). Other names, such as `appmenu`, are
/// ignored. A setting that leaves buttons out is respected, also one like `appmenu:` that leaves out all. Without a
/// setting, or with one that is empty or has neither a colon nor a known name, there are all three.
#[must_use]
pub fn button_order(layout: Option<&str>) -> Vec<WindowButton> {
    let layout = layout.unwrap_or_default().trim();
    let mut buttons = Vec::new();
    for name in layout.split([':', ',']) {
        let button = match name.trim() {
            "minimize" => WindowButton::Minimise,
            "maximize" => WindowButton::Maximise,
            "close" => WindowButton::Close,
            _ => continue,
        };
        if !buttons.contains(&button) {
            buttons.push(button);
        }
    }
    if buttons.is_empty() && !layout.contains(':') {
        return vec![
            WindowButton::Minimise,
            WindowButton::Maximise,
            WindowButton::Close,
        ];
    }
    buttons
}

/// Who draws the window buttons, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptionStyle {
    /// Round buttons, as on Linux.
    Round,
    /// Flat ones as high as the top bar, as on Windows.
    Flat,
    /// The system's own, as on macOS.
    System,
}

/// The style on a system, named as in [`std::env::consts::OS`].
#[must_use]
pub fn caption_style(system: &str) -> CaptionStyle {
    match system {
        "windows" => CaptionStyle::Flat,
        "macos" => CaptionStyle::System,
        _ => CaptionStyle::Round,
    }
}

/// The lengths that the room for the window buttons is made of.
#[derive(Clone, Copy, Debug)]
pub struct Lengths {
    /// Between the content and the window's edge.
    pub page: f32,
    /// Left of the content, for the system's buttons.
    pub system: f32,
    /// The width of a flat button.
    pub flat: f32,
    /// Between the content and the flat buttons.
    pub flat_clear: f32,
    /// The width of a round button.
    pub round: f32,
    /// Between two round buttons.
    pub round_gap: f32,
    /// Between the round buttons and the window's edge.
    pub round_inset: f32,
    /// Between the content and the round buttons.
    pub round_clear: f32,
}

/// Where a row at the top of the window starts.
#[must_use]
pub fn start(style: CaptionStyle, lengths: &Lengths) -> f32 {
    match style {
        CaptionStyle::System => lengths.system,
        CaptionStyle::Round | CaptionStyle::Flat => lengths.page,
    }
}

/// The space that a row at the top of the window leaves at its end, next to this many buttons.
#[must_use]
pub fn end(style: CaptionStyle, buttons: f32, lengths: &Lengths) -> f32 {
    if buttons < 1.0 {
        return lengths.page;
    }
    match style {
        CaptionStyle::System => lengths.page,
        CaptionStyle::Flat => buttons * lengths.flat + lengths.flat_clear,
        CaptionStyle::Round => {
            let gaps = (buttons - 1.0) * lengths.round_gap;
            buttons * lengths.round + gaps + lengths.round_inset + lengths.round_clear
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WindowButton::{Close, Maximise, Minimise};
    use super::*;

    #[test]
    fn the_setting_gives_the_order() {
        for (layout, expected) in [
            ("close,maximize", vec![Close, Maximise]),
            (":minimize,maximize,close", vec![Minimise, Maximise, Close]),
            ("close,minimize:", vec![Close, Minimise]),
            ("close:maximize", vec![Close, Maximise]),
            ("appmenu:close", vec![Close]),
            (":", vec![]),
            ("icon:shade,close", vec![Close]),
            ("close:minimize,close", vec![Close, Minimise]),
            (" : minimize , close ", vec![Minimise, Close]),
            ("appmenu:", vec![]),
            (":icon, foo", vec![]),
        ] {
            assert_eq!(button_order(Some(layout)), expected, "{layout:?}");
        }
    }

    #[test]
    fn each_system_has_its_style() {
        for (system, style) in [
            ("linux", CaptionStyle::Round),
            ("windows", CaptionStyle::Flat),
            ("macos", CaptionStyle::System),
            ("freebsd", CaptionStyle::Round),
        ] {
            assert_eq!(caption_style(system), style, "{system}");
        }
    }

    #[test]
    fn the_top_row_keeps_clear_of_the_buttons() {
        let lengths = Lengths {
            page: 1.0,
            system: 2.0,
            flat: 10.0,
            flat_clear: 3.0,
            round: 100.0,
            round_gap: 20.0,
            round_inset: 5.0,
            round_clear: 7.0,
        };
        for (style, start_, ends) in [
            (CaptionStyle::Round, 1.0, [1.0, 112.0, 352.0]),
            (CaptionStyle::Flat, 1.0, [1.0, 13.0, 33.0]),
            (CaptionStyle::System, 2.0, [1.0, 1.0, 1.0]),
        ] {
            assert!((start(style, &lengths) - start_).abs() < 1e-3, "{style:?}");
            for (buttons, expected) in [0.0, 1.0, 3.0].into_iter().zip(ends) {
                let room = end(style, buttons, &lengths);
                assert!(
                    (room - expected).abs() < 1e-3,
                    "{style:?} {buttons}: {room}"
                );
            }
        }
    }

    #[test]
    fn a_setting_that_is_not_a_layout_gives_all_three() {
        for layout in ["foo", "foo, bar", ","] {
            assert_eq!(
                button_order(Some(layout)),
                [Minimise, Maximise, Close],
                "{layout:?}"
            );
        }
    }

    #[test]
    fn without_a_setting_there_are_all_three() {
        for layout in [None, Some(""), Some(" ")] {
            assert_eq!(
                button_order(layout),
                [Minimise, Maximise, Close],
                "{layout:?}"
            );
        }
    }
}
