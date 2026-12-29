//! Details and pictures of an item: what an NFO file and the providers say, and the store that keeps the pictures.

use std::fmt;
use std::time::Duration;

use crate::{Interrupt, ItemKey, ItemMetadata, MatchItemKind, SearchError, SearchKind, TmdbId};

/// Details of a provider are fetched again after this time (ADR-0071).
pub const REFRESH_DETAILS_AFTER: Duration = Duration::from_hours(150 * 24);
/// Nothing that a provider said is kept longer (ADR-0071).
pub const KEEP_DETAILS_FOR: Duration = Duration::from_hours(180 * 24);
/// Details without a text or picture, or of a new release, are fetched again after this time.
pub const REFRESH_INCOMPLETE_AFTER: Duration = Duration::from_hours(7 * 24);
/// A time that lies further in the future than this comes from a wrong clock and counts as expired.
pub const CLOCK_TOLERANCE: Duration = Duration::from_hours(24);

/// Whose details are wanted. Its `Debug` shows no id and nothing of the NFO file (ADR-0028).
pub struct DetailsRequest<'a> {
    /// What the item is; an episode with the numbers in the name of its file.
    pub kind: MatchItemKind,
    /// Its match. Without one no provider is asked.
    pub id: Option<TmdbId>,
    /// Whether the user chose the match.
    pub chosen: bool,
    /// Asks no provider. The id still tells whether the NFO file describes this title.
    pub local_only: bool,
    /// The content of the NFO file beside it.
    pub nfo: Option<&'a [u8]>,
}

impl fmt::Debug for DetailsRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DetailsRequest")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .field("chosen", &self.chosen)
            .field("local_only", &self.local_only)
            .field("has_nfo", &self.nfo.is_some())
            .finish()
    }
}

/// What is known about an item. The keys of pictures in `metadata` are empty; the addresses stand beside it, best
/// first. Its `Debug` shows counts only (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Details {
    /// The texts, dates, numbers, people and genres.
    pub metadata: ItemMetadata,
    /// Addresses of posters.
    pub posters: Vec<String>,
    /// Addresses of backdrops; of an episode its stills.
    pub backdrops: Vec<String>,
    /// Addresses of logos.
    pub logos: Vec<String>,
    /// The address of a photo for each of `metadata.credits`, in their order.
    pub photos: Vec<Option<String>>,
}

impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Details")
            .field("metadata", &self.metadata)
            .field("posters", &self.posters.len())
            .field("backdrops", &self.backdrops.len())
            .field("logos", &self.logos.len())
            .field("photos", &self.photos.iter().flatten().count())
            .finish()
    }
}

/// What an NFO file says about the match. Its `Debug` shows only what is there (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct NfoHint {
    /// The match, confirmed by the provider.
    pub key: Option<ItemKey>,
    /// The title to search for.
    pub title: Option<String>,
    /// The year to search for.
    pub year: Option<u16>,
}

impl fmt::Debug for NfoHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NfoHint")
            .field("has_key", &self.key.is_some())
            .field("has_title", &self.title.is_some())
            .field("has_year", &self.year.is_some())
            .finish()
    }
}

/// What NFO files and providers say. Blocking by design; callers run it off the UI thread (ADR-0031).
pub trait DetailsSource: Send + Sync {
    /// What an NFO file says about the match of a film or show. A key in it is one that the provider knows. A file that
    /// cannot be read says nothing, and neither does an id that the provider refuses.
    ///
    /// # Errors
    /// Returns [`SearchError`] when the provider cannot be asked about an id in the file, or when interrupted.
    fn hint(
        &self,
        nfo: &[u8],
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<NfoHint, SearchError>;

    /// Joins the NFO file and the providers. Without an id, or with `local_only`, it needs no network and fails only
    /// when interrupted.
    ///
    /// # Errors
    /// Returns [`SearchError`] when a provider cannot be reached, asks to slow down, refuses the key or fails, or when
    /// interrupted. An answer that will stay the same is no error: nothing is known then.
    fn details(
        &self,
        request: &DetailsRequest<'_>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError>;
}

/// A picture that is in the store. Its `Debug` shows neither its name nor anything made from it (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its name in the store, 64 hexadecimal digits.
    pub key: String,
    /// The `BlurHash` placeholder.
    pub blurhash: String,
    /// The colour that washes the room behind it.
    pub wash_rgb: [u8; 3],
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Picture")
            .field("has_key", &!self.key.is_empty())
            .field("has_blurhash", &!self.blurhash.is_empty())
            .finish_non_exhaustive()
    }
}

/// Why a picture is not in the store. Messages carry no address (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
    /// It is not there, not a picture, too large or at an address that is not allowed. Trying again does not help.
    #[error("the picture cannot be used")]
    Unusable,
    /// It cannot be loaded or stored now.
    #[error("the picture is unavailable")]
    Unavailable,
    /// The caller triggered the interrupt.
    #[error("interrupted")]
    Interrupted,
}

/// Fetches, checks and keeps pictures. Blocking by design; callers run it off the UI thread (ADR-0031).
pub trait PictureStore: Send + Sync {
    /// Keeps the picture at `url`. One that the store has may be used without loading it again.
    ///
    /// # Errors
    /// Returns [`PictureError`] when the picture cannot be used, cannot be loaded or stored now, or when interrupted.
    fn keep_url(&self, url: &str, interrupt: &Interrupt) -> Result<Picture, PictureError>;

    /// Keeps a picture of the user, from the bytes of its file. It does not expire.
    ///
    /// # Errors
    /// Returns [`PictureError`] when the bytes are no picture that can be used, or cannot be stored.
    fn keep_file(&self, bytes: &[u8]) -> Result<Picture, PictureError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;

    #[test]
    fn times_are_those_of_the_decision() {
        let days = |duration: Duration| duration.as_secs() / 86_400;
        assert_eq!(days(REFRESH_DETAILS_AFTER), 150);
        assert_eq!(days(KEEP_DETAILS_FOR), 180);
        assert_eq!(days(REFRESH_INCOMPLETE_AFTER), 7);
        assert_eq!(days(CLOCK_TOLERANCE), 1);
    }

    #[test]
    fn debug_shows_no_id_address_or_title() {
        let request = DetailsRequest {
            kind: MatchItemKind::Episode {
                show: ItemId(7),
                season: Some(2),
                episode: 5,
            },
            id: Some(TmdbId::Show(4321)),
            chosen: true,
            local_only: false,
            nfo: Some(b"<movie><title>Glass Harbour</title></movie>"),
        };
        let details = Details {
            metadata: ItemMetadata {
                title: Some("Glass Harbour".to_owned()),
                ..ItemMetadata::default()
            },
            posters: vec!["https://example.test/a".to_owned(); 3],
            backdrops: vec!["https://example.test/b".to_owned(); 2],
            logos: vec!["https://example.test/c".to_owned()],
            photos: vec![None, Some("https://example.test/d".to_owned())],
        };
        let hint = NfoHint {
            key: Some(ItemKey::movie(4321)),
            title: Some("Glass Harbour".to_owned()),
            year: Some(1994),
        };
        let picture = Picture {
            key: "c0ffee".to_owned(),
            blurhash: "LEHV6n".to_owned(),
            wash_rgb: [11, 22, 33],
        };
        let shown = [
            (
                format!("{request:?}"),
                &[
                    "id: Some(Show(..))",
                    "chosen: true",
                    "local_only: false",
                    "has_nfo: true",
                ][..],
            ),
            (
                format!("{details:?}"),
                &["posters: 3", "backdrops: 2", "logos: 1", "photos: 1"],
            ),
            (
                format!("{hint:?}"),
                &["has_key: true", "has_title: true", "has_year: true"],
            ),
            (
                format!("{picture:?}"),
                &["has_key: true", "has_blurhash: true"],
            ),
            (
                format!("{:?}", NfoHint::default()),
                &["has_key: false", "has_title: false", "has_year: false"],
            ),
            (
                format!(
                    "{:?}",
                    Picture {
                        key: String::new(),
                        blurhash: String::new(),
                        wash_rgb: [0; 3],
                    }
                ),
                &["has_key: false", "has_blurhash: false"],
            ),
        ];
        for (text, told) in &shown {
            for secret in [
                "4321", "Glass", "example", "1994", "movie>", "c0ffee", "LEHV6n",
            ] {
                assert!(!text.contains(secret), "{secret} in {text}");
            }
            for part in *told {
                assert!(text.contains(part), "{part} not in {text}");
            }
        }
    }

    #[test]
    fn errors_name_no_picture() {
        assert_eq!(
            PictureError::Unusable.to_string(),
            "the picture cannot be used"
        );
        assert_eq!(
            PictureError::Unavailable.to_string(),
            "the picture is unavailable"
        );
        assert_eq!(PictureError::Interrupted.to_string(), "interrupted");
    }
}
