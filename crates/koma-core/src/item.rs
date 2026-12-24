//! What the user can keep a state for: a film, a show, an episode or a single file, under a key that outlives renames,
//! moves and a rebuilt library (ADR-0062).

use std::fmt;

use crate::MediaTime;

/// The key under which the state of an item is stored (ADR-0027, ADR-0062).
///
/// It can hold a title, so it never goes into a log or an error message (ADR-0028); its `Debug` leaves the key out.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ItemKey(String);

impl ItemKey {
    /// A film found at TMDB.
    #[must_use]
    pub fn movie(id: u64) -> ItemKey {
        ItemKey(format!("tmdb:movie:{id}"))
    }

    /// A show found at TMDB.
    #[must_use]
    pub fn show(id: u64) -> ItemKey {
        ItemKey(format!("tmdb:show:{id}"))
    }

    /// The TMDB show id when this key has the canonical form `tmdb:show:<id>`.
    #[must_use]
    pub fn tmdb_show_id(&self) -> Option<u64> {
        let rest = self.0.strip_prefix("tmdb:show:")?;
        if rest.is_empty()
            || !rest.bytes().all(|byte| byte.is_ascii_digit())
            || (rest.len() > 1 && rest.starts_with('0'))
        {
            return None;
        }
        rest.parse().ok()
    }

    /// An episode of a show found at TMDB.
    #[must_use]
    pub fn episode(show: u64, season: u16, episode: u16) -> ItemKey {
        ItemKey(format!("tmdb:episode:{show}:{season}:{episode}"))
    }

    /// A show without a match, by its title in the plain form of ADR-0062. A show without a title has no key.
    #[must_use]
    pub fn unmatched_show(plain_title: &str, year: Option<u16>) -> Option<ItemKey> {
        let year = year.map(|year| year.to_string()).unwrap_or_default();
        (!plain_title.is_empty()).then(|| ItemKey(format!("name:show:{plain_title}:{year}")))
    }

    /// A file without a match, by its size in bytes and the SHA-256 of its first and last 64 KiB. An empty file has no
    /// fingerprint, so the caller does not ask for its key.
    #[must_use]
    pub fn file(size: u64, hash: &[u8; 32]) -> ItemKey {
        let start = format!("file:{size}:");
        ItemKey(
            hash.iter()
                .fold(start, |key, byte| key + &format!("{byte:02x}")),
        )
    }

    /// A key that was stored before, as [`ItemKey::as_str`] gave it.
    #[must_use]
    pub fn stored(text: String) -> ItemKey {
        ItemKey(text)
    }

    /// The key as it is stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ItemKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ItemKey(..)")
    }
}

/// How far the user is with an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Never started, and not marked as watched. A show: none of its episodes is.
    Unwatched,
    /// Has a position to go on from. A show: one of its episodes has, or only some are watched.
    InProgress,
    /// Marked as watched. A show: all its episodes are.
    Watched,
}

/// What the user did with an item. The default is that of an item nobody has touched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ItemState {
    /// Where playing goes on; zero when it starts at the beginning.
    pub position: MediaTime,
    /// Whether the item counts as watched. It can have a position too, when it is watched again.
    pub watched: bool,
    /// Whether it is a favourite.
    pub favourite: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_form_of_the_decision() {
        let mut hash = [0; 32];
        hash[0] = 0xAB;
        hash[31] = 0x0C;
        let file = format!("file:70000:ab{}0c", "00".repeat(30));
        let cases = [
            (ItemKey::movie(12), "tmdb:movie:12"),
            (ItemKey::show(34), "tmdb:show:34"),
            (ItemKey::episode(34, 0, 5), "tmdb:episode:34:0:5"),
            (ItemKey::file(70_000, &hash), file.as_str()),
        ];
        for (key, text) in cases {
            assert_eq!(key.as_str(), text);
            assert!(ItemKey::stored(text.to_owned()) == key, "{text}");
        }
    }

    #[test]
    fn tmdb_show_id_parses_only_show_keys() {
        assert_eq!(ItemKey::show(0).tmdb_show_id(), Some(0));
        assert_eq!(ItemKey::show(42).tmdb_show_id(), Some(42));
        assert_eq!(ItemKey::show(u64::MAX).tmdb_show_id(), Some(u64::MAX));
        assert_eq!(ItemKey::movie(42).tmdb_show_id(), None);
        assert_eq!(
            ItemKey::unmatched_show("static bloom", Some(2019))
                .unwrap()
                .tmdb_show_id(),
            None
        );
        for bad in [
            "tmdb:show:",
            "tmdb:show:abc",
            "tmdb:show:+42",
            "tmdb:show:0042",
            "tmdb:show: 42",
            "tmdb:show:42 ",
            "tmdb:show:42:1",
            "tmdb:show:18446744073709551616",
        ] {
            assert_eq!(
                ItemKey::stored(bad.to_owned()).tmdb_show_id(),
                None,
                "{bad}"
            );
        }
    }

    #[test]
    fn a_show_without_a_match_needs_a_title() {
        let key = |title, year| ItemKey::unmatched_show(title, year);
        let text = |title, year| key(title, year).unwrap().as_str().to_owned();
        assert_eq!(
            text("static bloom", Some(2019)),
            "name:show:static bloom:2019"
        );
        assert_eq!(text("static bloom", None), "name:show:static bloom:");
        assert_eq!(key("", Some(2019)), None);
    }

    #[test]
    fn debug_output_holds_no_title() {
        let key = ItemKey::unmatched_show("static bloom", None).unwrap();
        assert_eq!(format!("{key:?}"), "ItemKey(..)");
    }

    #[test]
    fn an_untouched_item_starts_at_the_beginning() {
        let untouched = ItemState {
            position: MediaTime::ZERO,
            watched: false,
            favourite: false,
        };
        assert_eq!(ItemState::default(), untouched);
    }
}
