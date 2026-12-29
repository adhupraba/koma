//! Koma's metadata crate: Kodi-style NFO parsing, API-key resolution, merge rules, and TMDB/Fanart.tv providers
//! (ADR-0009, ADR-0026, ADR-0028).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod catalogue;
pub mod fanart;
pub mod keys;
pub mod merge;
pub mod nfo;
pub mod tmdb;
pub mod types;

pub use catalogue::Catalogue;
pub use fanart::{FANART_API_BASE, FANART_CACHE_TTL, FanartClient};
pub use keys::{
    ApiKeys, BUILT_IN_FANART_PROJECT_KEY, BUILT_IN_TMDB_KEY, KeySource, ResolvedKey,
    TMDB_ATTRIBUTION,
};
pub use merge::{merge_episode, merge_film, merge_show, rank_artwork};
pub use nfo::{
    MAX_NFO_BYTES, MAX_XML_ATTRIBUTES, MAX_XML_DEPTH, MAX_XML_NODES, NfoDocument, parse_nfo,
};
pub use tmdb::{TMDB_API_BASE, TMDB_CACHE_TTL, TMDB_IMAGE_BASE, TmdbClient, image_url};
pub use types::{
    ArtworkCandidate, ArtworkKind, ArtworkSource, EpisodeMetadata, ExternalIds, FilmMetadata,
    MetadataError, PersonCredit, ShowMetadata,
};
