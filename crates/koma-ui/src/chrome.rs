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
/// ignored. A setting that leaves a button out is respected; without a setting, or with an empty one, there are all
/// three.
#[must_use]
pub fn button_order(layout: Option<&str>) -> Vec<WindowButton> {
    let layout = layout.map(str::trim).filter(|layout| !layout.is_empty());
    let mut buttons = Vec::new();
    for name in layout
        .unwrap_or("minimize,maximize,close")
        .split([':', ','])
    {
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
    buttons
}

#[cfg(test)]
mod tests {
    use super::WindowButton::{Close, Maximise, Minimise};
    use super::*;

    #[test]
    fn the_setting_gives_the_order() {
        for (layout, expected) in [
            (":minimize,maximize,close", vec![Minimise, Maximise, Close]),
            ("close,minimize:", vec![Close, Minimise]),
            ("close:maximize", vec![Close, Maximise]),
            ("appmenu:close", vec![Close]),
            (":", vec![]),
            ("icon:shade,close", vec![Close]),
            ("close:minimize,close", vec![Close, Minimise]),
            (" : minimize , close ", vec![Minimise, Close]),
        ] {
            assert_eq!(button_order(Some(layout)), expected, "{layout:?}");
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
