//! Metadata merge rules and artwork ranking.
//!
//! Local NFO fields take precedence over TMDB where present. Fanart.tv supplements clear logos, clearart, extra
//! backdrops and posters. Artwork candidates are deduplicated by URL and ranked by preferred language match, source
//! and likes.

use std::collections::HashSet;

use crate::types::{
    ArtworkCandidate, EpisodeMetadata, ExternalIds, FilmMetadata, PersonCredit, ShowMetadata,
};

/// Merges optional local NFO metadata, TMDB film metadata and Fanart.tv artwork into one [`FilmMetadata`].
#[must_use]
pub fn merge_film(
    nfo: Option<FilmMetadata>,
    tmdb: Option<FilmMetadata>,
    fanart: Vec<ArtworkCandidate>,
    preferred_lang: &str,
) -> FilmMetadata {
    let nfo = nfo.unwrap_or_default();
    let tmdb = tmdb.unwrap_or_default();
    let mut artwork = nfo.artwork;
    artwork.extend(tmdb.artwork);
    artwork.extend(fanart);
    FilmMetadata {
        ids: merge_ids(nfo.ids, tmdb.ids),
        title: nfo.title.or(tmdb.title),
        original_title: nfo.original_title.or(tmdb.original_title),
        overview: nfo.overview.or(tmdb.overview),
        tagline: nfo.tagline.or(tmdb.tagline),
        year: nfo.year.or(tmdb.year),
        released: nfo.released.or(tmdb.released),
        runtime_secs: nfo.runtime_secs.or(tmdb.runtime_secs),
        genres: if nfo.genres.is_empty() {
            tmdb.genres
        } else {
            nfo.genres
        },
        rating_tenths: nfo.rating_tenths.or(tmdb.rating_tenths),
        certification: nfo.certification.or(tmdb.certification),
        credits: merge_credits(nfo.credits, tmdb.credits),
        artwork: rank_artwork(artwork, preferred_lang),
    }
}

/// Merges optional local NFO metadata, TMDB show metadata and Fanart.tv artwork into one [`ShowMetadata`].
#[must_use]
pub fn merge_show(
    nfo: Option<ShowMetadata>,
    tmdb: Option<ShowMetadata>,
    fanart: Vec<ArtworkCandidate>,
    preferred_lang: &str,
) -> ShowMetadata {
    let nfo = nfo.unwrap_or_default();
    let tmdb = tmdb.unwrap_or_default();
    let mut artwork = nfo.artwork;
    artwork.extend(tmdb.artwork);
    artwork.extend(fanart);
    ShowMetadata {
        ids: merge_ids(nfo.ids, tmdb.ids),
        title: nfo.title.or(tmdb.title),
        original_title: nfo.original_title.or(tmdb.original_title),
        overview: nfo.overview.or(tmdb.overview),
        year: nfo.year.or(tmdb.year),
        released: nfo.released.or(tmdb.released),
        genres: if nfo.genres.is_empty() {
            tmdb.genres
        } else {
            nfo.genres
        },
        rating_tenths: nfo.rating_tenths.or(tmdb.rating_tenths),
        certification: nfo.certification.or(tmdb.certification),
        credits: merge_credits(nfo.credits, tmdb.credits),
        artwork: rank_artwork(artwork, preferred_lang),
    }
}

/// Merges optional local NFO metadata and TMDB episode metadata into one [`EpisodeMetadata`].
#[must_use]
pub fn merge_episode(
    nfo: Option<EpisodeMetadata>,
    tmdb: Option<EpisodeMetadata>,
    preferred_lang: &str,
) -> EpisodeMetadata {
    let nfo = nfo.unwrap_or_default();
    let tmdb = tmdb.unwrap_or_default();
    let mut artwork = nfo.artwork;
    artwork.extend(tmdb.artwork);
    EpisodeMetadata {
        ids: merge_ids(nfo.ids, tmdb.ids),
        season: nfo.season.or(tmdb.season),
        episode: nfo.episode.or(tmdb.episode),
        title: nfo.title.or(tmdb.title),
        overview: nfo.overview.or(tmdb.overview),
        year: nfo.year.or(tmdb.year),
        released: nfo.released.or(tmdb.released),
        runtime_secs: nfo.runtime_secs.or(tmdb.runtime_secs),
        rating_tenths: nfo.rating_tenths.or(tmdb.rating_tenths),
        credits: merge_credits(nfo.credits, tmdb.credits),
        artwork: rank_artwork(artwork, preferred_lang),
    }
}

/// Ranks and deduplicates artwork candidates across mixed [`ArtworkKind`] values (callers should filter by kind
/// first when selecting a single role): the preferred language, then no language, then the others; within one of
/// these the NFO file, TMDB and Fanart.tv; then the likes. Equals keep their order, so that the first choice of a
/// provider stays first. Sorting runs before deduplication so that the better entry wins when a URL appears
/// multiple times.
#[must_use]
pub fn rank_artwork(
    mut candidates: Vec<ArtworkCandidate>,
    preferred_lang: &str,
) -> Vec<ArtworkCandidate> {
    let pref = lang_prefix(preferred_lang);
    candidates.sort_by(|a, b| {
        language_rank(a.language.as_deref(), pref)
            .cmp(&language_rank(b.language.as_deref(), pref))
            .then_with(|| a.source.cmp(&b.source))
            .then_with(|| b.likes.cmp(&a.likes))
    });
    let mut seen = HashSet::new();
    candidates.retain(|item| seen.insert(item.url.clone()));
    candidates
}

/// For each role, the people of the NFO file in their order when it names anyone in that role, else those of TMDB.
/// A person of the file takes what the file lacks, the photo and the character, from the person of TMDB with the
/// same role and name.
fn merge_credits(nfo: Vec<PersonCredit>, tmdb: Vec<PersonCredit>) -> Vec<PersonCredit> {
    let name = |credit: &PersonCredit| name_key(&credit.name);
    let mut merged: Vec<PersonCredit> = nfo
        .into_iter()
        .map(|mut person| {
            let same =
                |other: &&PersonCredit| other.role == person.role && name(other) == name(&person);
            if let Some(other) = tmdb.iter().find(same) {
                person.character = person.character.or_else(|| other.character.clone());
                person.photo = person.photo.or_else(|| other.photo.clone());
            }
            person
        })
        .collect();
    let named: Vec<_> = merged.iter().map(|person| person.role).collect();
    merged.extend(
        tmdb.into_iter()
            .filter(|other| !named.contains(&other.role)),
    );
    merged
}

/// What two writings of the name of one person share.
pub(crate) fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn merge_ids(primary: ExternalIds, fallback: ExternalIds) -> ExternalIds {
    ExternalIds {
        tmdb: primary.tmdb.or(fallback.tmdb),
        imdb: primary.imdb.or(fallback.imdb),
        tvdb: primary.tvdb.or(fallback.tvdb),
    }
}

pub(crate) fn lang_prefix(lang: &str) -> Option<&str> {
    let head = match lang.split_once(['-', '_']) {
        Some((prefix, _)) => prefix,
        None => lang,
    };
    let trimmed = head.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

/// 0 for the preferred language, 1 for no language, 2 for another.
pub(crate) fn language_rank(candidate_lang: Option<&str>, preferred_prefix: Option<&str>) -> u8 {
    let Some(candidate_prefix) = candidate_lang.and_then(lang_prefix) else {
        return 1;
    };
    if preferred_prefix.is_some_and(|pref| candidate_prefix.eq_ignore_ascii_case(pref)) {
        0
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ArtworkKind, ArtworkSource, PersonCredit};
    use koma_core::CreditRole;

    fn art(url: &str, lang: Option<&str>, w: u32, h: u32, likes: u32) -> ArtworkCandidate {
        ArtworkCandidate {
            kind: ArtworkKind::Poster,
            url: url.to_owned(),
            language: lang.map(str::to_owned),
            width: Some(w),
            height: Some(h),
            likes,
            source: ArtworkSource::Fanart,
        }
    }

    #[test]
    fn merge_film_prefers_nfo_and_fills_gaps_from_tmdb() {
        let nfo = FilmMetadata {
            title: Some("Local Title".to_owned()),
            released: Some("1994-11-05".to_owned()),
            genres: vec!["Sci-Fi".to_owned()],
            ids: ExternalIds {
                tmdb: Some(10),
                ..ExternalIds::default()
            },
            ..FilmMetadata::default()
        };
        let tmdb = FilmMetadata {
            title: Some("Remote Title".to_owned()),
            released: Some("1995-01-02".to_owned()),
            overview: Some("Remote plot".to_owned()),
            genres: vec!["Drama".to_owned()],
            credits: vec![PersonCredit {
                name: "Actor".to_owned(),
                role: CreditRole::Cast,
                character: None,
                photo: None,
            }],
            ids: ExternalIds {
                tmdb: Some(99),
                imdb: Some("tt1".to_owned()),
                tvdb: Some(55),
            },
            ..FilmMetadata::default()
        };
        let merged = merge_film(
            Some(nfo),
            Some(tmdb.clone()),
            vec![art("https://f.test/logo.png", Some("en"), 800, 300, 2)],
            "en-US",
        );
        assert_eq!(merged.title.as_deref(), Some("Local Title"));
        assert_eq!(merged.released.as_deref(), Some("1994-11-05"));
        assert_eq!(merged.overview.as_deref(), Some("Remote plot"));
        assert_eq!(merged.genres, vec!["Sci-Fi"]);
        assert_eq!(merged.credits.len(), 1);
        assert_eq!(merged.ids.tmdb, Some(10));
        assert_eq!(merged.ids.imdb.as_deref(), Some("tt1"));
        assert_eq!(merged.ids.tvdb, Some(55));
        assert_eq!(merged.artwork.len(), 1);

        let fallback_only = merge_film(None, Some(tmdb), Vec::new(), "en");
        assert_eq!(fallback_only.title.as_deref(), Some("Remote Title"));
        assert_eq!(fallback_only.released.as_deref(), Some("1995-01-02"));
        assert_eq!(fallback_only.genres, vec!["Drama"]);

        let nfo_credits = FilmMetadata {
            credits: vec![PersonCredit {
                name: "Nfo Actor".to_owned(),
                role: CreditRole::Director,
                character: None,
                photo: None,
            }],
            ..FilmMetadata::default()
        };
        assert_eq!(
            merge_film(Some(nfo_credits), None, Vec::new(), "en").credits[0].name,
            "Nfo Actor"
        );
    }

    #[test]
    fn merge_show_and_episode_apply_same_precedence() {
        let show = merge_show(
            Some(ShowMetadata {
                title: Some("Local Show".to_owned()),
                ..ShowMetadata::default()
            }),
            Some(ShowMetadata {
                title: Some("Remote Show".to_owned()),
                released: Some("2021-02-03".to_owned()),
                overview: Some("Show plot".to_owned()),
                genres: vec!["Drama".to_owned()],
                credits: vec![PersonCredit {
                    name: "Creator".to_owned(),
                    role: CreditRole::Writer,
                    character: None,
                    photo: None,
                }],
                ..ShowMetadata::default()
            }),
            vec![art("https://f.test/show.png", None, 500, 500, 1)],
            "en",
        );
        assert_eq!(show.title.as_deref(), Some("Local Show"));
        assert_eq!(show.overview.as_deref(), Some("Show plot"));
        assert_eq!(show.released.as_deref(), Some("2021-02-03"));
        assert_eq!(show.genres, vec!["Drama"]);
        assert_eq!(show.credits.len(), 1);
        assert_eq!(show.artwork.len(), 1);

        let show_nfo = merge_show(
            Some(ShowMetadata {
                genres: vec!["Comedy".to_owned()],
                credits: vec![PersonCredit {
                    name: "Local".to_owned(),
                    role: CreditRole::Director,
                    character: None,
                    photo: None,
                }],
                ..ShowMetadata::default()
            }),
            None,
            Vec::new(),
            "en",
        );
        assert_eq!(show_nfo.genres, vec!["Comedy"]);
        assert_eq!(show_nfo.credits.len(), 1);

        let ep = merge_episode(
            Some(EpisodeMetadata {
                title: Some("Local Ep".to_owned()),
                credits: vec![PersonCredit {
                    name: "Guest".to_owned(),
                    role: CreditRole::Cast,
                    character: None,
                    photo: None,
                }],
                ..EpisodeMetadata::default()
            }),
            Some(EpisodeMetadata {
                title: Some("Remote Ep".to_owned()),
                released: Some("2021-02-10".to_owned()),
                overview: Some("Ep plot".to_owned()),
                ..EpisodeMetadata::default()
            }),
            "en",
        );
        assert_eq!(ep.title.as_deref(), Some("Local Ep"));
        assert_eq!(ep.overview.as_deref(), Some("Ep plot"));
        assert_eq!(ep.released.as_deref(), Some("2021-02-10"));
        assert_eq!(ep.credits.len(), 1);
        let ep_fallback = merge_episode(
            None,
            Some(EpisodeMetadata {
                credits: vec![PersonCredit {
                    name: "Remote Guest".to_owned(),
                    role: CreditRole::Cast,
                    character: None,
                    photo: None,
                }],
                ..EpisodeMetadata::default()
            }),
            "en",
        );
        assert_eq!(ep_fallback.credits.len(), 1);
    }

    /// The catalogue shows none of these.
    #[test]
    fn the_nfo_wins_over_the_original_title_and_the_numbers() {
        let film = |title: &str| FilmMetadata {
            original_title: Some(title.to_owned()),
            ..FilmMetadata::default()
        };
        let merged = merge_film(Some(film("Own")), Some(film("Remote")), Vec::new(), "en");
        assert_eq!(merged.original_title.as_deref(), Some("Own"));
        let show = |title: &str| ShowMetadata {
            original_title: Some(title.to_owned()),
            ..ShowMetadata::default()
        };
        let merged = merge_show(Some(show("Own")), Some(show("Remote")), Vec::new(), "en");
        assert_eq!(merged.original_title.as_deref(), Some("Own"));
        let episode = |season, episode| EpisodeMetadata {
            season: Some(season),
            episode: Some(episode),
            ..EpisodeMetadata::default()
        };
        let merged = merge_episode(Some(episode(1, 2)), Some(episode(3, 4)), "en");
        assert_eq!((merged.season, merged.episode), (Some(1), Some(2)));
    }

    #[test]
    fn credits_of_a_name_match_without_the_spaces_around_it() {
        let person = |name: &str, character: Option<&str>, photo: Option<&str>| PersonCredit {
            name: name.to_owned(),
            role: CreditRole::Cast,
            character: character.map(str::to_owned),
            photo: photo.map(str::to_owned),
        };
        let film = |credits| FilmMetadata {
            credits,
            ..FilmMetadata::default()
        };
        let merged = merge_film(
            Some(film(vec![person("Ann Actor ", None, None)])),
            Some(film(vec![person(" Ann Actor", Some("Role"), Some("a"))])),
            Vec::new(),
            "en",
        );
        assert_eq!(
            merged.credits,
            [person("Ann Actor ", Some("Role"), Some("a"))]
        );
        // A photo that the file has is kept.
        let merged = merge_film(
            Some(film(vec![person("Ann Actor", None, Some("own"))])),
            Some(film(vec![person("Ann Actor", None, Some("a"))])),
            Vec::new(),
            "en",
        );
        assert_eq!(merged.credits, [person("Ann Actor", None, Some("own"))]);
    }

    #[test]
    fn rank_artwork_orders_by_language_then_source_then_likes() {
        let from = |source, url: &str, lang, likes| ArtworkCandidate {
            source,
            ..art(url, lang, 500, 750, likes)
        };
        let ranked = rank_artwork(
            vec![
                from(ArtworkSource::Fanart, "fanart-en-few", Some("en"), 1),
                from(ArtworkSource::Fanart, "fanart-none", None, 99),
                from(ArtworkSource::Tmdb, "tmdb-fr", Some("fr"), 0),
                from(ArtworkSource::Tmdb, "tmdb-none", None, 0),
                from(ArtworkSource::Fanart, "fanart-en-many", Some("en-US"), 20),
                from(ArtworkSource::Tmdb, "tmdb-en", Some("en"), 0),
                from(ArtworkSource::Nfo, "nfo-en", Some("en"), 0),
            ],
            "en-GB",
        );
        let urls: Vec<&str> = ranked.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "nfo-en",
                "tmdb-en",
                "fanart-en-many",
                "fanart-en-few",
                "tmdb-none",
                "fanart-none",
                "tmdb-fr",
            ]
        );
    }

    #[test]
    fn rank_artwork_keeps_the_order_of_the_provider_among_equals() {
        // Neither the size nor the address decides: the first is the provider's first choice.
        let ranked = rank_artwork(
            vec![
                art("w780/z.jpg", Some("en"), 10, 15, 0),
                art("original/a.jpg", Some("en"), 1000, 1500, 0),
                art("m.jpg", Some("en"), 500, 750, 0),
            ],
            "en",
        );
        let urls: Vec<&str> = ranked.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(urls, ["w780/z.jpg", "original/a.jpg", "m.jpg"]);
    }

    #[test]
    fn rank_artwork_keeps_the_order_of_many_equals() {
        // A sort that is not stable keeps the order of a short list, so this one is long and mixed.
        let language = |number: usize| number.is_multiple_of(3).then_some("en");
        let ranked = rank_artwork(
            (0..90)
                .map(|number| art(&format!("{number}"), language(number), 1, 1, 0))
                .collect(),
            "en",
        );
        let urls: Vec<String> = ranked.into_iter().map(|c| c.url).collect();
        let expected: Vec<String> = (0..90)
            .step_by(3)
            .chain((0..90).filter(|number: &usize| !number.is_multiple_of(3)))
            .map(|number| format!("{number}"))
            .collect();
        assert_eq!(urls, expected);
    }

    #[test]
    fn rank_artwork_keeps_one_of_each_address() {
        // The better of the two stays, even when it comes second.
        let dedup = rank_artwork(
            vec![
                art("https://a.test/dup.jpg", Some("en_US"), 0, 0, 0),
                art("https://a.test/dup.jpg", Some("en_US"), 1000, 1500, 15),
            ],
            "en-GB",
        );
        assert_eq!(dedup.len(), 1);
        assert_eq!(dedup[0].likes, 15);

        // Empty preferred_lang must not promote Some("") above real languages or None.
        let empty_pref = rank_artwork(
            vec![
                art("https://a.test/empty.jpg", Some(""), 500, 500, 1),
                art("https://a.test/en.jpg", Some("en"), 500, 500, 5),
                art("https://a.test/none.jpg", None, 500, 500, 2),
            ],
            "",
        );
        let empty_urls: Vec<&str> = empty_pref.iter().map(|c| c.url.as_str()).collect();
        assert_eq!(
            empty_urls,
            vec![
                "https://a.test/none.jpg",
                "https://a.test/empty.jpg",
                "https://a.test/en.jpg",
            ]
        );
    }
}
