//! Kodi-style NFO XML parser with strict ADR-0026 limits.

use roxmltree::{Document, Error as XmlError, Node, ParsingOptions};

use crate::types::{
    EpisodeMetadata, ExternalIds, FilmMetadata, MetadataError, PersonCredit, PersonRole,
    ShowMetadata,
};

/// Maximum accepted NFO file size in bytes (1 MiB, ADR-0026).
pub const MAX_NFO_BYTES: usize = 1024 * 1024;

/// Maximum accepted XML element nesting depth (root element is depth 1, ADR-0026).
pub const MAX_XML_DEPTH: usize = 64;

/// Maximum accepted XML node count.
pub const MAX_XML_NODES: u32 = 50_000;

/// Maximum accepted attributes on a single XML element (guards against quadratic duplicate checks in `roxmltree`).
pub const MAX_XML_ATTRIBUTES: usize = 256;

/// Parsed contents of a Kodi-style NFO file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NfoDocument {
    /// `<movie>` document.
    Film(FilmMetadata),
    /// `<tvshow>` document.
    Show(ShowMetadata),
    /// `<episodedetails>` document.
    Episode(EpisodeMetadata),
}

/// Parses a Kodi-style NFO document from raw bytes.
///
/// Rejects inputs larger than [`MAX_NFO_BYTES`], DTD declarations, entity expansion, documents deeper than
/// [`MAX_XML_DEPTH`], documents exceeding [`MAX_XML_NODES`], or elements with more than [`MAX_XML_ATTRIBUTES`]
/// attributes (ADR-0026).
///
/// # Errors
/// Returns [`MetadataError::NfoLimit`] when a security limit is exceeded, and [`MetadataError::InvalidNfo`] for
/// invalid UTF-8, malformed XML, or an unsupported root element.
pub fn parse_nfo(bytes: &[u8]) -> Result<NfoDocument, MetadataError> {
    if bytes.len() > MAX_NFO_BYTES {
        return Err(MetadataError::NfoLimit);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| MetadataError::InvalidNfo)?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    check_attribute_count(text)?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(text, options).map_err(|err| match err {
        XmlError::DtdDetected | XmlError::NodesLimitReached => MetadataError::NfoLimit,
        _ => MetadataError::InvalidNfo,
    })?;
    let root = doc.root_element();
    check_depth(root, 1)?;
    match root.tag_name().name() {
        "movie" => Ok(NfoDocument::Film(parse_film(root))),
        "tvshow" => Ok(NfoDocument::Show(parse_show(root))),
        "episodedetails" => Ok(NfoDocument::Episode(parse_episode(root))),
        _ => Err(MetadataError::InvalidNfo),
    }
}

fn check_attribute_count(input: &str) -> Result<(), MetadataError> {
    let mut rest = input;
    while let Some(index) = rest.find('<') {
        rest = &rest[index..];
        if let Some(after_open) = rest.strip_prefix("<!--") {
            let Some((_, after_comment)) = after_open.split_once("-->") else {
                break;
            };
            rest = after_comment;
        } else if let Some(after_open) = rest.strip_prefix("<![CDATA[") {
            let Some((_, after_cdata)) = after_open.split_once("]]>") else {
                break;
            };
            rest = after_cdata;
        } else if let Some(after_open) = rest.strip_prefix("<?") {
            let Some((_, after_pi)) = after_open.split_once("?>") else {
                break;
            };
            rest = after_pi;
        } else if rest.starts_with("<!") {
            break;
        } else {
            let Some(after_tag) = scan_start_tag(&rest[1..])? else {
                break;
            };
            rest = after_tag;
        }
    }
    Ok(())
}

fn scan_start_tag(after_open: &str) -> Result<Option<&str>, MetadataError> {
    let mut quote = None;
    let mut attributes = 0usize;
    for (index, byte) in after_open.bytes().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'=' => {
                    attributes += 1;
                    if attributes > MAX_XML_ATTRIBUTES {
                        return Err(MetadataError::NfoLimit);
                    }
                }
                b'>' => return Ok(Some(&after_open[index + 1..])),
                _ => {}
            },
        }
    }
    Ok(None)
}

fn check_depth(node: Node<'_, '_>, depth: usize) -> Result<(), MetadataError> {
    if depth > MAX_XML_DEPTH {
        return Err(MetadataError::NfoLimit);
    }
    node.children()
        .filter(Node::is_element)
        .try_for_each(|child| check_depth(child, depth + 1))
}

fn parse_film(root: Node<'_, '_>) -> FilmMetadata {
    FilmMetadata {
        ids: parse_ids(root),
        title: child_text(root, "title"),
        original_title: child_text(root, "originaltitle"),
        overview: child_text(root, "plot").or_else(|| child_text(root, "outline")),
        tagline: child_text(root, "tagline"),
        year: child_text(root, "year")
            .and_then(|s| parse_year(&s))
            .or_else(|| child_text(root, "premiered").and_then(|s| parse_year(&s))),
        runtime_secs: child_text(root, "runtime").and_then(|s| parse_runtime_secs(&s)),
        genres: child_texts(root, "genre"),
        rating_tenths: parse_rating_tenths(root),
        certification: child_text(root, "mpaa").or_else(|| child_text(root, "certification")),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn parse_show(root: Node<'_, '_>) -> ShowMetadata {
    ShowMetadata {
        ids: parse_ids(root),
        title: child_text(root, "title"),
        original_title: child_text(root, "originaltitle"),
        overview: child_text(root, "plot").or_else(|| child_text(root, "outline")),
        year: child_text(root, "year")
            .and_then(|s| parse_year(&s))
            .or_else(|| child_text(root, "premiered").and_then(|s| parse_year(&s))),
        genres: child_texts(root, "genre"),
        rating_tenths: parse_rating_tenths(root),
        certification: child_text(root, "mpaa").or_else(|| child_text(root, "certification")),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn parse_episode(root: Node<'_, '_>) -> EpisodeMetadata {
    EpisodeMetadata {
        ids: parse_ids(root),
        season: child_text(root, "season").and_then(|s| s.parse::<u16>().ok()),
        episode: child_text(root, "episode").and_then(|s| s.parse::<u16>().ok()),
        title: child_text(root, "title"),
        overview: child_text(root, "plot").or_else(|| child_text(root, "outline")),
        year: child_text(root, "aired").and_then(|s| parse_year(&s)),
        runtime_secs: child_text(root, "runtime").and_then(|s| parse_runtime_secs(&s)),
        rating_tenths: parse_rating_tenths(root),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn parse_ids(root: Node<'_, '_>) -> ExternalIds {
    let mut ids = ExternalIds::default();
    for node in root.children().filter(|n| n.has_tag_name("uniqueid")) {
        let Some(value) = node_text(node) else {
            continue;
        };
        let kind = node.attribute("type").unwrap_or("");
        match kind.to_ascii_lowercase().as_str() {
            "tmdb" if ids.tmdb.is_none() => {
                ids.tmdb = value.parse::<u64>().ok();
            }
            "imdb" if ids.imdb.is_none() => {
                ids.imdb = Some(value);
            }
            "tvdb" if ids.tvdb.is_none() => {
                ids.tvdb = value.parse::<u64>().ok();
            }
            _ => {}
        }
    }
    if let Some(legacy) = child_text(root, "id") {
        if legacy.starts_with("tt") && ids.imdb.is_none() {
            ids.imdb = Some(legacy);
        } else if ids.tmdb.is_none() {
            ids.tmdb = legacy.parse::<u64>().ok();
        }
    }
    ids
}

fn parse_credits(root: Node<'_, '_>) -> Vec<PersonCredit> {
    let mut out = Vec::new();
    for name in child_texts(root, "director") {
        out.push(PersonCredit {
            name,
            role: PersonRole::Director,
            character: None,
        });
    }
    for name in child_texts(root, "writer")
        .into_iter()
        .chain(child_texts(root, "credits"))
    {
        out.push(PersonCredit {
            name,
            role: PersonRole::Writer,
            character: None,
        });
    }
    for actor in root.children().filter(|n| n.has_tag_name("actor")) {
        if let Some(name) = child_text(actor, "name") {
            out.push(PersonCredit {
                name,
                role: PersonRole::Cast,
                character: child_text(actor, "role"),
            });
        }
    }
    out
}

fn parse_rating_tenths(root: Node<'_, '_>) -> Option<u8> {
    let nested = root
        .children()
        .find(|n| n.has_tag_name("ratings"))
        .and_then(|ratings| ratings.children().find(|n| n.has_tag_name("rating")))
        .and_then(|rating| child_text(rating, "value"));
    let text = nested.or_else(|| child_text(root, "rating"))?;
    let val = text.parse::<f64>().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let scaled = (val.min(10.0) * 10.0).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded above: `scaled` is finite and clamped to `[0.0, 100.0]`.
    Some(scaled as u8)
}

fn parse_year(text: &str) -> Option<u16> {
    let digits = text.get(..4)?;
    let year = digits.parse::<u16>().ok()?;
    (1888..=2100).contains(&year).then_some(year)
}

fn parse_runtime_secs(text: &str) -> Option<u32> {
    let mins = text.parse::<u32>().ok()?;
    (mins > 0).then(|| mins.saturating_mul(60))
}

fn child_text(parent: Node<'_, '_>, tag: &str) -> Option<String> {
    parent
        .children()
        .find(|n| n.has_tag_name(tag))
        .and_then(node_text)
}

fn child_texts(parent: Node<'_, '_>, tag: &str) -> Vec<String> {
    parent
        .children()
        .filter(|n| n.has_tag_name(tag))
        .filter_map(node_text)
        .collect()
}

fn node_text(node: Node<'_, '_>) -> Option<String> {
    let text = node.text()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_movie_show_and_episode_nfo_documents() {
        let movie = b"\xef\xbb\xbf<?xml version=\"1.0\" encoding=\"UTF-8\"?>
            <!-- comment -->
            <?pi ok?>
            <movie>
                <title>Glass Harbour</title>
                <originaltitle>Port de Verre</originaltitle>
                <plot>A keeper guards a lighthouse.</plot>
                <outline>Ignored outline.</outline>
                <tagline>Light in the fog.</tagline>
                <premiered>1994-11-05</premiered>
                <runtime>102</runtime>
                <genre>Drama</genre>
                <genre>Mystery</genre>
                <ratings><rating name=\"tmdb\"><value>8.26</value></rating></ratings>
                <mpaa>PG-13</mpaa>
                <director>Ada Director</director>
                <writer>Ben Writer</writer>
                <credits>Cara Credits</credits>
                <actor><name>Dana Lead</name><role>Keeper</role></actor>
                <uniqueid type=\"tmdb\" default=\"true\">42</uniqueid>
                <uniqueid type=\"imdb\">tt0011223</uniqueid>
                <uniqueid type=\"tvdb\">999</uniqueid>
                <uniqueid type=\"other\">ignored</uniqueid>
                <uniqueid type=\"tmdb\">99999</uniqueid>
                <uniqueid type=\"imdb\">tt9999999</uniqueid>
                <uniqueid type=\"tvdb\">88888</uniqueid>
                <id>77</id>
            </movie>";
        assert_eq!(
            parse_nfo(movie).unwrap(),
            NfoDocument::Film(FilmMetadata {
                ids: ExternalIds {
                    tmdb: Some(42),
                    imdb: Some("tt0011223".to_owned()),
                    tvdb: Some(999),
                },
                title: Some("Glass Harbour".to_owned()),
                original_title: Some("Port de Verre".to_owned()),
                overview: Some("A keeper guards a lighthouse.".to_owned()),
                tagline: Some("Light in the fog.".to_owned()),
                year: Some(1994),
                runtime_secs: Some(6120),
                genres: vec!["Drama".to_owned(), "Mystery".to_owned()],
                rating_tenths: Some(83),
                certification: Some("PG-13".to_owned()),
                credits: vec![
                    PersonCredit {
                        name: "Ada Director".to_owned(),
                        role: PersonRole::Director,
                        character: None
                    },
                    PersonCredit {
                        name: "Ben Writer".to_owned(),
                        role: PersonRole::Writer,
                        character: None
                    },
                    PersonCredit {
                        name: "Cara Credits".to_owned(),
                        role: PersonRole::Writer,
                        character: None
                    },
                    PersonCredit {
                        name: "Dana Lead".to_owned(),
                        role: PersonRole::Cast,
                        character: Some("Keeper".to_owned())
                    },
                ],
                artwork: Vec::new(),
            })
        );

        let show = b"<tvshow>
            <title>Static Bloom</title>
            <outline><![CDATA[Fallback outline]]></outline>
            <year>2021</year>
            <rating>7.4</rating>
            <certification>TV-14</certification>
            <id>tt7654321</id>
        </tvshow>";
        assert_eq!(
            parse_nfo(show).unwrap(),
            NfoDocument::Show(ShowMetadata {
                ids: ExternalIds {
                    tmdb: None,
                    imdb: Some("tt7654321".to_owned()),
                    tvdb: None
                },
                title: Some("Static Bloom".to_owned()),
                overview: Some("Fallback outline".to_owned()),
                year: Some(2021),
                rating_tenths: Some(74),
                certification: Some("TV-14".to_owned()),
                ..ShowMetadata::default()
            })
        );
    }

    #[test]
    fn parses_episode_nfo_document() {
        let episode = b"<episodedetails>
            <title>Pilot</title>
            <season>1</season>
            <episode>2</episode>
            <aired>2021-01-15</aired>
            <runtime>45</runtime>
            <id>555</id>
        </episodedetails>";
        assert_eq!(
            parse_nfo(episode).unwrap(),
            NfoDocument::Episode(EpisodeMetadata {
                ids: ExternalIds {
                    tmdb: Some(555),
                    imdb: None,
                    tvdb: None
                },
                season: Some(1),
                episode: Some(2),
                title: Some("Pilot".to_owned()),
                year: Some(2021),
                runtime_secs: Some(2700),
                ..EpisodeMetadata::default()
            })
        );
    }

    #[test]
    fn enforces_size_dtd_depth_attribute_and_utf8_limits() {
        assert_eq!(MAX_NFO_BYTES, 1_048_576);
        let mut exact_max = b"<movie/>".to_vec();
        exact_max.resize(MAX_NFO_BYTES, b' ');
        assert_eq!(
            parse_nfo(&exact_max).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        let too_big = vec![b' '; MAX_NFO_BYTES + 1];
        assert_eq!(parse_nfo(&too_big), Err(MetadataError::NfoLimit));

        let dtd = b"<!DOCTYPE movie [<!ENTITY x 'y'>]><movie><title>&x;</title></movie>";
        assert_eq!(parse_nfo(dtd), Err(MetadataError::NfoLimit));

        let nested = |levels: usize| {
            let mut s = String::new();
            for _ in 0..levels {
                s.push_str("<a>");
            }
            for _ in 0..levels {
                s.push_str("</a>");
            }
            s
        };
        assert_eq!(
            parse_nfo(nested(MAX_XML_DEPTH).as_bytes()),
            Err(MetadataError::InvalidNfo) // passes depth check, rejected as unknown root
        );
        assert_eq!(
            parse_nfo(nested(MAX_XML_DEPTH + 1).as_bytes()),
            Err(MetadataError::NfoLimit)
        );
        assert_eq!(
            parse_nfo(nested(MAX_XML_DEPTH + 2).as_bytes()),
            Err(MetadataError::NfoLimit)
        );

        let with_attrs = |count: usize| {
            let mut s = String::from("<movie><item");
            for i in 0..count {
                use std::fmt::Write as _;
                let _ = write!(s, " a{i}=\"x=y\"");
            }
            s.push_str("/></movie>");
            s
        };
        assert_eq!(
            parse_nfo(with_attrs(MAX_XML_ATTRIBUTES).as_bytes()).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(
            parse_nfo(with_attrs(MAX_XML_ATTRIBUTES + 1).as_bytes()),
            Err(MetadataError::NfoLimit)
        );
        assert_eq!(
            parse_nfo(with_attrs(MAX_XML_ATTRIBUTES + 2).as_bytes()),
            Err(MetadataError::NfoLimit)
        );

        assert_eq!(scan_start_tag("ab><c/>"), Ok(Some("<c/>")));
        let mut two_tags = String::from("<movie><first");
        for i in 0..200 {
            use std::fmt::Write as _;
            let _ = write!(two_tags, " a{i}=\"1\"");
        }
        two_tags.push_str("/><second");
        for i in 0..200 {
            use std::fmt::Write as _;
            let _ = write!(two_tags, " b{i}=\"1\"");
        }
        two_tags.push_str("/></movie>");
        assert_eq!(
            parse_nfo(two_tags.as_bytes()).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );

        assert_eq!(parse_nfo(&[0xff, 0xfe]), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_nfo(b"<movie>"), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_nfo(b"<unknown/>"), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_nfo(b"<!-- unclosed"), Err(MetadataError::InvalidNfo));
        assert_eq!(
            parse_nfo(b"<![CDATA[ unclosed"),
            Err(MetadataError::InvalidNfo)
        );
        assert_eq!(parse_nfo(b"<?pi unclosed"), Err(MetadataError::InvalidNfo));
        assert_eq!(
            parse_nfo(b"<movie attr=\"1"),
            Err(MetadataError::InvalidNfo)
        );
    }

    #[test]
    fn handles_edge_case_years_runtimes_and_ratings() {
        let show_premiered = b"<tvshow><premiered>2019-06-01</premiered></tvshow>";
        assert_eq!(
            parse_nfo(show_premiered).unwrap(),
            NfoDocument::Show(ShowMetadata {
                year: Some(2019),
                ..ShowMetadata::default()
            })
        );

        let edge = b"<movie>
            <year>1800</year>
            <runtime>0</runtime>
            <rating>-1.0</rating>
            <uniqueid type=\"tmdb\"></uniqueid>
            <actor><role>NoName</role></actor>
            <plot>   </plot>
        </movie>";
        assert_eq!(
            parse_nfo(edge).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(parse_year("2025"), Some(2025));
        assert_eq!(parse_year("abcd"), None);
        assert_eq!(parse_year("22"), None);
        assert_eq!(parse_runtime_secs("not-a-number"), None);
        assert_eq!(
            parse_nfo(b"<movie><rating>NaN</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(
            parse_nfo(b"<movie><rating>abc</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(
            parse_nfo(b"<movie><rating>0.0</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata {
                rating_tenths: Some(0),
                ..FilmMetadata::default()
            })
        );
        assert_eq!(
            parse_nfo(b"<movie><rating>15.0</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata {
                rating_tenths: Some(100),
                ..FilmMetadata::default()
            })
        );
    }
}
