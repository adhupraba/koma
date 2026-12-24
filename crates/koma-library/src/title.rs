//! Titles in the plain form of ADR-0062, in which two spellings of a title are the same text.

#[cfg(test)]
mod tests;

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};
use icu_properties::{
    CodePointMapData,
    props::{GeneralCategory, GeneralCategoryGroup, Script},
};

/// `title` in lower case and composed form, with only its letters and digits and their marks, and with single spaces
/// between the words. Latin, Greek and Cyrillic letters lose their accents. A title without letters and digits keeps
/// its signs.
pub(crate) fn plain(title: &str) -> String {
    let lower = title.to_lowercase();
    let mut plain = String::with_capacity(lower.len());
    // The letter or digit that a mark would belong to.
    let mut base = None;
    for c in DecomposingNormalizerBorrowed::new_nfd()
        .normalize(&lower)
        .chars()
    {
        if is_mark(c) {
            match base {
                Some(letter) if has_accents(letter) => {}
                Some(_) => plain.push(c),
                None => plain.push(' '),
            }
        } else if c.is_alphanumeric() {
            base = Some(c);
            plain.push(c);
        } else {
            base = None;
            plain.push(' ');
        }
    }
    let words = single_spaced(&plain);
    let words = if words.is_empty() {
        single_spaced(&lower)
    } else {
        words
    };
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(&words)
        .into_owned()
}

fn single_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_mark(c: char) -> bool {
    GeneralCategoryGroup::Mark.contains(CodePointMapData::<GeneralCategory>::new().get(c))
}

/// Whether the marks of `letter` are accents. In other scripts a mark can be a vowel or make another letter.
fn has_accents(letter: char) -> bool {
    matches!(
        CodePointMapData::<Script>::new().get(letter),
        Script::Latin | Script::Greek | Script::Cyrillic
    )
}
