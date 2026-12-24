use super::plain;
use proptest::prelude::*;

#[test]
fn spellings_of_a_title_have_one_plain_form() {
    for (title, expected) in [
        ("Glass Harbour", "glass harbour"),
        ("  GLASS -- Harbour!  ", "glass harbour"),
        ("Zoé's Harbour: Part 2", "zoe s harbour part 2"),
        // Composed and decomposed, as macOS writes file names.
        ("Zo\u{e9}", "zoe"),
        ("Zoe\u{301}", "zoe"),
        ("İzorin", "izorin"),
        ("Λιμάνι", "λιμανι"),
        ("Ёлкин Край", "елкин краи"),
        // A letter of its own, not an accent.
        ("Røde Łuna", "røde łuna"),
        // Other scripts keep their marks.
        ("हिन्दी, घाट", "हिन्दी घाट"),
        ("ท่าเรือ", "ท่าเรือ"),
        ("ガラスの港", "ガラスの港"),
        ("カ\u{3099}ラスの港", "ガラスの港"),
        ("玻璃港：第2部", "玻璃港 第2部"),
        ("유리 항구", "유리 항구"),
        // A mark on a digit stays.
        ("Harbour 1\u{20e3}", "harbour 1\u{20e3}"),
        // A mark without a letter or digit is a sign.
        ("Glass \u{301}Harbour", "glass harbour"),
        ("Glass-\u{94d}Harbour", "glass harbour"),
        ("???", "???"),
        ("  ?  ! ", "? !"),
        ("", ""),
    ] {
        assert_eq!(plain(title), expected, "{title}");
    }
}

proptest! {
    #[test]
    fn a_plain_title_stays_as_it_is(title in any::<String>()) {
        let once = plain(&title);
        prop_assert_eq!(plain(&once), once);
    }
}
