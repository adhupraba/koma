//! What the user can keep a state for: a film, a show, an episode or a single file, under a key that outlives renames,
//! moves and a rebuilt library (ADR-0062).

use std::fmt;

use crate::MediaTime;

/// What a key of TMDB stands for. Its `Debug` names only the variant (ADR-0028).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TmdbId {
    /// A film.
    Movie(u64),
    /// A show.
    Show(u64),
    /// An episode, by its show and its numbers.
    Episode {
        /// The id of the show.
        show: u64,
        /// The season number (0 for specials).
        season: u16,
        /// The episode number.
        episode: u16,
    },
}

impl fmt::Debug for TmdbId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TmdbId::Movie(_) => "Movie(..)",
            TmdbId::Show(_) => "Show(..)",
            TmdbId::Episode { .. } => "Episode(..)",
        })
    }
}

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

    /// The match that this key stands for; `None` for a key without a match or one that Koma would not have written.
    #[must_use]
    pub fn tmdb(&self) -> Option<TmdbId> {
        let mut parts = self.0.split(':').skip(1);
        let kind = parts.next()?;
        let id = parts.next()?.parse().ok()?;
        let (found, written) = match kind {
            "movie" => (TmdbId::Movie(id), ItemKey::movie(id)),
            "show" => (TmdbId::Show(id), ItemKey::show(id)),
            "episode" => {
                let season = parts.next()?.parse().ok()?;
                let episode = parts.next()?.parse().ok()?;
                let found = TmdbId::Episode {
                    show: id,
                    season,
                    episode,
                };
                (found, ItemKey::episode(id, season, episode))
            }
            _ => return None,
        };
        // Writing the key again refuses another start, leading zeros, signs and further parts.
        (written == *self).then_some(found)
    }

    /// The TMDB show id when this key has the canonical form `tmdb:show:<id>`.
    #[must_use]
    pub fn tmdb_show_id(&self) -> Option<u64> {
        match self.tmdb()? {
            TmdbId::Show(id) => Some(id),
            _ => None,
        }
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
    fn tmdb_keys_are_read_back() {
        let episode = |show, season, episode| TmdbId::Episode {
            show,
            season,
            episode,
        };
        let cases = [
            (ItemKey::episode(34, 2, 5), episode(34, 2, 5)),
            (ItemKey::show(34), TmdbId::Show(34)),
            (ItemKey::movie(12), TmdbId::Movie(12)),
            (ItemKey::movie(0), TmdbId::Movie(0)),
            (ItemKey::show(u64::MAX), TmdbId::Show(u64::MAX)),
            (
                ItemKey::episode(u64::MAX, u16::MAX, u16::MAX),
                episode(u64::MAX, u16::MAX, u16::MAX),
            ),
            (ItemKey::episode(0, 0, 0), episode(0, 0, 0)),
        ];
        for (key, id) in cases {
            let text = key.as_str();
            assert!(key.tmdb() == Some(id), "{text}");
        }
    }

    #[test]
    fn keys_koma_would_not_write_are_no_match() {
        for bad in [
            "",
            "tmdb",
            "tmdb:movie",
            "tmdb:movie:",
            "tmdb:movie:x",
            "tmdb:movie:01",
            "tmdb:movie:+1",
            "tmdb:movie:-1",
            "tmdb:movie: 1",
            "tmdb:movie:1 ",
            "tmdb:movie:1:2",
            "tmdb:movie:18446744073709551616",
            "tmdb:person:1",
            "tmdb:Movie:1",
            "TMDB:movie:1",
            "imdb:movie:1",
            ":movie:1",
            "tmdb:episode:1",
            "tmdb:episode:1:2",
            "tmdb:episode:1:x:3",
            "tmdb:episode:1:2:x",
            "tmdb:episode:1:2:3:4",
            "tmdb:episode:1:02:3",
            "tmdb:episode:1:2:03",
            "tmdb:episode:1:65536:3",
            "tmdb:episode:1:2:65536",
        ] {
            assert!(ItemKey::stored(bad.to_owned()).tmdb().is_none(), "{bad}");
        }
        for key in [
            ItemKey::unmatched_show("static bloom", Some(2019)).unwrap(),
            ItemKey::file(70_000, &[0xAB; 32]),
            ItemKey::stored("name:show:tmdb:movie:1".to_owned()),
        ] {
            assert!(key.tmdb().is_none());
        }
    }

    #[test]
    fn a_tmdb_id_names_only_its_kind() {
        let episode = TmdbId::Episode {
            show: 4321,
            season: 2,
            episode: 5,
        };
        assert_eq!(format!("{:?}", TmdbId::Movie(4321)), "Movie(..)");
        assert_eq!(format!("{:?}", TmdbId::Show(4321)), "Show(..)");
        assert_eq!(format!("{episode:?}"), "Episode(..)");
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
