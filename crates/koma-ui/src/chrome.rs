//! The order of the window buttons Koma draws (ADR-0020).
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
