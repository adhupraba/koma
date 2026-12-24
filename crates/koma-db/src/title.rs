//! Titles as they are sorted and compared with a search text.

use icu_normalizer::DecomposingNormalizerBorrowed;

const ARTICLES: [&str; 3] = ["the", "a", "an"];

/// `text` in lower case and without accents.
pub(crate) fn fold(text: &str) -> String {
    DecomposingNormalizerBorrowed::new_nfkd()
        .normalize(&text.to_lowercase())
        .chars()
        // Accents of Latin, Greek and Cyrillic letters. The marks of other scripts make other letters.
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .collect()
}

/// `title` folded, without the signs and the article in front if anything is left then.
pub(crate) fn sort_title(title: &str) -> String {
    let folded = fold(title);
    let words = folded.trim_start_matches(|c: char| !c.is_alphanumeric());
    match words.split_once(' ') {
        _ if words.is_empty() => folded.as_str(),
        Some((article, rest)) if ARTICLES.contains(&article) && !rest.trim().is_empty() => {
            rest.trim_start()
        }
        _ => words,
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_sort_without_case_accents_and_article() {
        for (title, sorted) in [
            ("Glass Harbour", "glass harbour"),
            ("The Glass Harbour", "glass harbour"),
            ("A  Lantern", "lantern"),
            ("An Élan", "elan"),
            ("Ångström", "angstrom"),
            ("Theory", "theory"),
            ("Another Day", "another day"),
            ("...And Night", "and night"),
            ("(The) End", "the) end"),
            ("“The Tide”", "tide”"),
            // Nothing would be left.
            ("The", "the"),
            ("A ", "a "),
            ("???", "???"),
            ("", ""),
            // A mark that makes another letter stays, full-width letters are the usual ones.
            ("ガラス", "カ\u{3099}ラス"),
            ("ＡＢＣ", "abc"),
        ] {
            assert_eq!(sort_title(title), sorted, "{title}");
        }
    }
}
