//! Shared metadata domain types and safe error values (ADR-0026, ADR-0028).

use std::fmt;

use koma_core::CreditRole;

/// External catalog identifiers associated with a film, show or episode. Its `Debug` omits the identifier values
/// (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ExternalIds {
    /// The Movie Database numeric ID.
    pub tmdb: Option<u64>,
    /// `IMDb` identifier (for example `tt0083658`).
    pub imdb: Option<String>,
    /// `TheTVDB` numeric ID (used by Fanart.tv for TV artwork).
    pub tvdb: Option<u64>,
}

impl fmt::Debug for ExternalIds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalIds")
            .field("has_tmdb", &self.tmdb.is_some())
            .field("has_imdb", &self.imdb.is_some())
            .field("has_tvdb", &self.tvdb.is_some())
            .finish()
    }
}

/// Kind of artwork image attached to a title or person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArtworkKind {
    /// Vertical poster artwork.
    Poster,
    /// Horizontal backdrop / fanart image.
    Backdrop,
    /// Transparent logo artwork (clearlogo).
    ClearLogo,
    /// Transparent character/title art (clearart).
    ClearArt,
    /// Episode thumbnail still.
    Still,
    /// Cast or crew portrait.
    Profile,
}

/// Where an [`ArtworkCandidate`] originated, in the order in which they are preferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ArtworkSource {
    /// Local NFO file.
    Nfo,
    /// TMDB image CDN.
    Tmdb,
    /// Fanart.tv API.
    Fanart,
}

/// One candidate artwork image returned by a provider or NFO file. Its `Debug` omits the URL (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct ArtworkCandidate {
    /// Artwork role.
    pub kind: ArtworkKind,
    /// Full HTTPS URL (or local path when sourced from NFO).
    pub url: String,
    /// Optional BCP 47 / ISO 639-1 language code.
    pub language: Option<String>,
    /// Image width in pixels, when reported.
    pub width: Option<u32>,
    /// Image height in pixels, when reported.
    pub height: Option<u32>,
    /// Community preference score (higher ranks first on ties).
    pub likes: u32,
    /// Provider that supplied this candidate.
    pub source: ArtworkSource,
}

impl fmt::Debug for ArtworkCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArtworkCandidate")
            .field("kind", &self.kind)
            .field("language", &self.language)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("likes", &self.likes)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// A cast or crew entry. Its `Debug` omits the person's name and character role (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct PersonCredit {
    /// Person's display name.
    pub name: String,
    /// What the person did.
    pub role: CreditRole,
    /// Character name for cast credits.
    pub character: Option<String>,
    /// The address of a photo of the person.
    pub photo: Option<String>,
}

impl fmt::Debug for PersonCredit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersonCredit")
            .field("role", &self.role)
            .field("has_character", &self.character.is_some())
            .field("has_photo", &self.photo.is_some())
            .finish_non_exhaustive()
    }
}

/// Metadata record for a film. Its `Debug` omits titles, plot, tagline, credits and external IDs (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FilmMetadata {
    /// External catalog identifiers.
    pub ids: ExternalIds,
    /// Display title.
    pub title: Option<String>,
    /// Original-language title.
    pub original_title: Option<String>,
    /// Synopsis / plot summary.
    pub overview: Option<String>,
    /// Short marketing tagline.
    pub tagline: Option<String>,
    /// Release year.
    pub year: Option<u16>,
    /// The release as `YYYY-MM-DD`.
    pub released: Option<String>,
    /// Runtime in seconds.
    pub runtime_secs: Option<u32>,
    /// Genre labels.
    pub genres: Vec<String>,
    /// Rating scaled to tenths (`0..=100`, where `82` represents `8.2 / 10`).
    pub rating_tenths: Option<u8>,
    /// Content rating / certificate (for example `PG-13`).
    pub certification: Option<String>,
    /// Cast and crew credits.
    pub credits: Vec<PersonCredit>,
    /// Candidate artwork images.
    pub artwork: Vec<ArtworkCandidate>,
}

impl fmt::Debug for FilmMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilmMetadata")
            .field("ids", &self.ids)
            .field("year", &self.year)
            .field("runtime_secs", &self.runtime_secs)
            .field("rating_tenths", &self.rating_tenths)
            .field("genres_len", &self.genres.len())
            .field("credits_len", &self.credits.len())
            .field("artwork_len", &self.artwork.len())
            .finish_non_exhaustive()
    }
}

/// Metadata record for a television show. Its `Debug` omits titles, plot, tagline, credits and IDs (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ShowMetadata {
    /// External catalog identifiers.
    pub ids: ExternalIds,
    /// Display title.
    pub title: Option<String>,
    /// Original-language title.
    pub original_title: Option<String>,
    /// Synopsis / plot summary.
    pub overview: Option<String>,
    /// First air year.
    pub year: Option<u16>,
    /// The first air date as `YYYY-MM-DD`.
    pub released: Option<String>,
    /// Genre labels.
    pub genres: Vec<String>,
    /// Rating scaled to tenths (`0..=100`).
    pub rating_tenths: Option<u8>,
    /// Content rating / certificate (for example `TV-MA`).
    pub certification: Option<String>,
    /// Cast and crew credits.
    pub credits: Vec<PersonCredit>,
    /// Candidate artwork images.
    pub artwork: Vec<ArtworkCandidate>,
}

impl fmt::Debug for ShowMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShowMetadata")
            .field("ids", &self.ids)
            .field("year", &self.year)
            .field("rating_tenths", &self.rating_tenths)
            .field("genres_len", &self.genres.len())
            .field("credits_len", &self.credits.len())
            .field("artwork_len", &self.artwork.len())
            .finish_non_exhaustive()
    }
}

/// Metadata record for a television episode. Its `Debug` omits title, plot and IDs (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct EpisodeMetadata {
    /// External catalog identifiers.
    pub ids: ExternalIds,
    /// Season number (`0` for specials), when known.
    pub season: Option<u16>,
    /// Episode number, when known.
    pub episode: Option<u16>,
    /// Episode title.
    pub title: Option<String>,
    /// Episode synopsis / plot summary.
    pub overview: Option<String>,
    /// Air year, when known.
    pub year: Option<u16>,
    /// The first air date as `YYYY-MM-DD`.
    pub released: Option<String>,
    /// Runtime in seconds.
    pub runtime_secs: Option<u32>,
    /// Rating scaled to tenths (`0..=100`).
    pub rating_tenths: Option<u8>,
    /// Episode cast/crew credits.
    pub credits: Vec<PersonCredit>,
    /// Candidate artwork images (typically stills).
    pub artwork: Vec<ArtworkCandidate>,
}

impl fmt::Debug for EpisodeMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EpisodeMetadata")
            .field("ids", &self.ids)
            .field("season", &self.season)
            .field("episode", &self.episode)
            .field("year", &self.year)
            .field("runtime_secs", &self.runtime_secs)
            .field("rating_tenths", &self.rating_tenths)
            .field("credits_len", &self.credits.len())
            .field("artwork_len", &self.artwork.len())
            .finish_non_exhaustive()
    }
}

/// The date if the text is a complete `YYYY-MM-DD` with a month of 1 to 12 and a day of 1 to 31.
pub(crate) fn full_date(text: &str) -> Option<String> {
    let shaped = text.len() == 10
        && text.bytes().enumerate().all(|(at, byte)| {
            if at == 4 || at == 7 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });
    // Both parts are two digits here, so that they compare as their numbers do.
    let complete =
        shaped && ("01"..="12").contains(&&text[5..7]) && ("01"..="31").contains(&&text[8..10]);
    complete.then(|| text.to_owned())
}

/// Safe errors produced by `koma-metadata` (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MetadataError {
    /// The NFO input exceeded the byte, node, attribute or nesting limit or contained a DTD (ADR-0026).
    #[error("nfo rejected by security limit")]
    NfoLimit,
    /// The NFO input was invalid UTF-8, malformed XML, or used an unsupported root element.
    #[error("invalid nfo document")]
    InvalidNfo,
    /// The requested provider has no configured API key (ADR-0009).
    #[error("missing api key")]
    MissingKey,
    /// A network error occurred while contacting a metadata service.
    #[error("{0}")]
    Network(#[from] koma_net::NetError),
    /// A provider returned an unexpected HTTP status code.
    #[error("provider returned http {0}")]
    HttpStatus(u16),
    /// A provider returned JSON that did not match the expected schema.
    #[error("invalid provider response")]
    InvalidResponse,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_redacts_titles_names_ids_and_urls() {
        let ids = ExternalIds {
            tmdb: Some(424_242),
            imdb: Some("tt1234567".to_owned()),
            tvdb: Some(9876),
        };
        let film = FilmMetadata {
            ids: ids.clone(),
            title: Some("Private Film".to_owned()),
            original_title: Some("Film Prive".to_owned()),
            overview: Some("Secret plot details".to_owned()),
            tagline: Some("Secret tagline".to_owned()),
            year: Some(2024),
            released: Some("2024-03-09".to_owned()),
            runtime_secs: Some(5400),
            genres: vec!["Drama".to_owned()],
            rating_tenths: Some(81),
            certification: Some("PG-13".to_owned()),
            credits: vec![PersonCredit {
                name: "Alice Example".to_owned(),
                role: CreditRole::Cast,
                character: Some("Detective".to_owned()),
                photo: Some("https://image.example.test/secret-photo.jpg".to_owned()),
            }],
            artwork: vec![ArtworkCandidate {
                kind: ArtworkKind::Poster,
                url: "https://image.example.test/secret-poster.jpg".to_owned(),
                language: Some("en".to_owned()),
                width: Some(1000),
                height: Some(1500),
                likes: 5,
                source: ArtworkSource::Tmdb,
            }],
        };
        let dbg = format!("{film:?}");
        let art_dbg = format!("{:?}", film.artwork[0]);
        let credit_dbg = format!("{:?}", film.credits[0]);
        for secret in [
            "424242",
            "tt1234567",
            "9876",
            "Private Film",
            "Film Prive",
            "Secret plot",
            "Secret tagline",
            "Alice Example",
            "Detective",
            "secret-poster",
            "secret-photo",
            "2024-03-09",
        ] {
            assert!(!dbg.contains(secret), "leaked {secret} in {dbg}");
            assert!(!art_dbg.contains(secret), "leaked {secret} in {art_dbg}");
            assert!(
                !credit_dbg.contains(secret),
                "leaked {secret} in {credit_dbg}"
            );
        }
        assert!(dbg.contains("has_tmdb: true"));
        assert!(art_dbg.contains("Poster"));
        assert!(credit_dbg.contains("Cast"));
        assert!(credit_dbg.contains("has_photo: true"));

        let show = ShowMetadata {
            ids: ids.clone(),
            title: Some("Private Show".to_owned()),
            original_title: Some("Show Prive".to_owned()),
            overview: Some("Secret show plot".to_owned()),
            credits: film.credits.clone(),
            artwork: film.artwork.clone(),
            ..ShowMetadata::default()
        };
        let show_dbg = format!("{show:?}");
        assert!(!show_dbg.contains("Private Show"));
        assert!(!show_dbg.contains("Secret show plot"));
        assert!(!show_dbg.contains("Alice Example"));
        assert!(!show_dbg.contains("secret-poster"));
        assert!(show_dbg.contains("has_tmdb: true"));

        let ep = EpisodeMetadata {
            ids,
            season: Some(1),
            episode: Some(2),
            title: Some("Private Episode".to_owned()),
            overview: Some("Secret episode plot".to_owned()),
            credits: film.credits,
            artwork: film.artwork,
            ..EpisodeMetadata::default()
        };
        let ep_dbg = format!("{ep:?}");
        assert!(!ep_dbg.contains("Private Episode"));
        assert!(!ep_dbg.contains("Secret episode plot"));
        assert!(!ep_dbg.contains("Alice Example"));
        assert!(!ep_dbg.contains("secret-poster"));
        assert!(ep_dbg.contains("season: Some(1)"));
    }

    #[test]
    fn dates_are_kept_only_when_complete() {
        for date in ["2020-02-03", "0001-01-01", "2020-12-31"] {
            assert_eq!(full_date(date).as_deref(), Some(date));
        }
        for date in [
            "",
            "2020",
            "2020-13-01",
            "2020-00-10",
            "2020-01-32",
            "2020-01-00",
            "2020/01/01",
            "2020-01/01",
            "2020/01-01",
            "+020-01-01",
            "-020-01-01",
            "2020-+1-01",
            "2020-01-+1",
            "20x0-01-01",
            "2020-aa-01",
            "2020-01-011",
            "2020-1-1",
            "tenletters",
            "2020-0é-1",
        ] {
            assert_eq!(full_date(date), None, "{date}");
        }
    }

    #[test]
    fn error_display_and_conversion_are_safe() {
        assert_eq!(
            MetadataError::NfoLimit.to_string(),
            "nfo rejected by security limit"
        );
        assert_eq!(
            MetadataError::InvalidNfo.to_string(),
            "invalid nfo document"
        );
        assert_eq!(MetadataError::MissingKey.to_string(), "missing api key");
        assert_eq!(
            MetadataError::HttpStatus(500).to_string(),
            "provider returned http 500"
        );
        assert_eq!(
            MetadataError::InvalidResponse.to_string(),
            "invalid provider response"
        );
        let net = MetadataError::from(koma_net::NetError::Offline);
        assert_eq!(net, MetadataError::Network(koma_net::NetError::Offline));
        assert_eq!(net.to_string(), "offline mode is enabled");
    }
}
