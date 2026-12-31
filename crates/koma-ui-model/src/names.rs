//! Names of sources, folders and files, as the interface shows them. They are text, never markup.
#![forbid(unsafe_code)]

/// The most characters of a name that a sentence shows. An endless name would push what follows it out of reach.
const NAME_LIMIT: usize = 80;

/// A name on one line: a control character or a line break becomes a space.
pub(crate) fn on_one_line(name: &str) -> String {
    let breaks =
        |character: char| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}');
    name.replace(breaks, " ")
}

/// A name in a sentence: on one line, and cut after [`NAME_LIMIT`] characters.
#[must_use]
pub fn shortened(name: &str) -> String {
    let name = on_one_line(name);
    if name.chars().nth(NAME_LIMIT).is_none() {
        return name;
    }
    name.chars().take(NAME_LIMIT - 1).chain(['…']).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_put_on_one_line() {
        assert_eq!(
            on_one_line("a\nb\tc\u{2028}d\u{2029}e\u{7}f <b>"),
            "a b c d e f <b>"
        );
    }

    #[test]
    fn a_long_name_is_cut() {
        let most = "n".repeat(80);
        assert_eq!(shortened(&most), most);
        assert_eq!(shortened(&"é".repeat(81)), format!("{}…", "é".repeat(79)));
        assert_eq!(shortened("a\nb"), "a b");
    }
}
