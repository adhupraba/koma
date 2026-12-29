//! Kodi-style NFO XML parser with strict ADR-0026 limits.

use koma_core::CreditRole;
use roxmltree::{Document, Error as XmlError, Node, ParsingOptions};

use crate::types::{
    EpisodeMetadata, ExternalIds, FilmMetadata, MetadataError, PersonCredit, ShowMetadata,
    full_date,
};

/// Maximum accepted NFO file size in bytes (1 MiB, ADR-0026).
pub const MAX_NFO_BYTES: usize = 1024 * 1024;

/// Maximum accepted XML element nesting depth (root element is depth 1, ADR-0026).
pub const MAX_XML_DEPTH: usize = 64;

/// Maximum accepted XML node count.
pub const MAX_XML_NODES: u32 = 50_000;

/// Maximum accepted attributes on a single XML element (`roxmltree 0.21.3` checks duplicate attributes pairwise,
/// matching `koma-subs::ttml`).
pub const MAX_XML_ATTRIBUTES: usize = 256;

// `roxmltree 0.21.3` copies all inherited namespaces into every element that declares one, so that the memory grows with
// the square of the declarations. Depth is only checked after parsing, so the declarations are counted before it.
const MAX_XML_NAMESPACES: usize = 64;

// What is kept of a file goes into the database and onto pages, so it has limits of its own, in letters and entries.
const MAX_NAME_LETTERS: usize = 500;
const MAX_OVERVIEW_LETTERS: usize = 10_000;
const MAX_LABEL_LETTERS: usize = 100;
const MAX_GENRES: usize = 32;
const MAX_CREDITS: usize = 200;

#[derive(Clone, Copy)]
enum NfoKind {
    Film,
    Show,
    Episode,
}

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

/// Parses a Kodi-style NFO file from raw bytes. It holds one document, the films of a `<movies>` element, or several
/// documents one after another, such as the episodes of a double episode.
///
/// What follows the last `>` is ignored: some programs write the address of a web page there. Long texts are cut and
/// long lists shortened.
///
/// Rejects inputs larger than [`MAX_NFO_BYTES`], DTD declarations, entity expansion, documents deeper than
/// [`MAX_XML_DEPTH`], documents exceeding [`MAX_XML_NODES`], elements with more than [`MAX_XML_ATTRIBUTES`]
/// attributes, or files with the word `xmlns` more than 64 times (ADR-0026). The limits count for the whole file.
///
/// # Errors
/// Returns [`MetadataError::NfoLimit`] when a security limit is exceeded, and [`MetadataError::InvalidNfo`] for
/// invalid UTF-8, malformed XML, or a file without a known document.
pub fn parse_nfo(bytes: &[u8]) -> Result<Vec<NfoDocument>, MetadataError> {
    if bytes.len() > MAX_NFO_BYTES {
        return Err(MetadataError::NfoLimit);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| MetadataError::InvalidNfo)?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let text = &text[..text.rfind('>').map_or(0, |last| last + 1)];
    check_attribute_count(text)?;
    // A declaration cannot be written without this word, so counting it anywhere in the file is enough.
    if text.matches("xmlns").nth(MAX_XML_NAMESPACES).is_some() {
        return Err(MetadataError::NfoLimit);
    }
    match parse_xml(text) {
        Ok(doc) => read_root(doc.root_element()),
        Err(MetadataError::NfoLimit) => Err(MetadataError::NfoLimit),
        Err(_) => read_several(text),
    }
}

fn parse_xml(text: &str) -> Result<Document<'_>, MetadataError> {
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        entity_resolver: None,
    };
    Document::parse_with_options(text, options).map_err(|err| match err {
        XmlError::DtdDetected | XmlError::NodesLimitReached => MetadataError::NfoLimit,
        _ => MetadataError::InvalidNfo,
    })
}

fn read_root(root: Node<'_, '_>) -> Result<Vec<NfoDocument>, MetadataError> {
    check_depth(root, 1)?;
    known(if root.has_tag_name("movies") {
        root.children()
            .filter(|n| n.has_tag_name("movie"))
            .map(|n| NfoDocument::Film(parse_film(n)))
            .collect()
    } else {
        parse_document(root).into_iter().collect()
    })
}

/// Reads documents that stand one after another, which is not XML, by putting one element around them.
fn read_several(text: &str) -> Result<Vec<NfoDocument>, MetadataError> {
    let text = text.trim_start();
    let text = text
        .strip_prefix("<?xml")
        .and_then(|declaration| declaration.split_once("?>"))
        .map_or(text, |(_, rest)| rest);
    let wrapped = format!("<nfo>{text}</nfo>");
    let doc = parse_xml(&wrapped)?;
    let mut documents = Vec::new();
    for child in doc.root_element().children() {
        check_depth(child, 1)?;
        documents.extend(parse_document(child));
    }
    known(documents)
}

fn known(documents: Vec<NfoDocument>) -> Result<Vec<NfoDocument>, MetadataError> {
    if documents.is_empty() {
        Err(MetadataError::InvalidNfo)
    } else {
        Ok(documents)
    }
}

fn parse_document(node: Node<'_, '_>) -> Option<NfoDocument> {
    match node.tag_name().name() {
        "movie" => Some(NfoDocument::Film(parse_film(node))),
        "tvshow" => Some(NfoDocument::Show(parse_show(node))),
        "episodedetails" => Some(NfoDocument::Episode(parse_episode(node))),
        _ => None,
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
        ids: parse_ids(root, NfoKind::Film),
        title: name_text(root, "title"),
        original_title: name_text(root, "originaltitle"),
        overview: overview_text(root),
        tagline: name_text(root, "tagline"),
        released: date_text(root, "premiered"),
        year: child_text(root, "year")
            .and_then(|s| parse_year(&s))
            .or_else(|| child_text(root, "premiered").and_then(|s| parse_year(&s))),
        runtime_secs: child_text(root, "runtime").and_then(|s| parse_runtime_secs(&s)),
        genres: genre_texts(root),
        rating_tenths: parse_rating_tenths(root),
        certification: certificate_text(root),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn parse_show(root: Node<'_, '_>) -> ShowMetadata {
    ShowMetadata {
        ids: parse_ids(root, NfoKind::Show),
        title: name_text(root, "title"),
        original_title: name_text(root, "originaltitle"),
        overview: overview_text(root),
        released: date_text(root, "premiered"),
        year: child_text(root, "year")
            .and_then(|s| parse_year(&s))
            .or_else(|| child_text(root, "premiered").and_then(|s| parse_year(&s))),
        genres: genre_texts(root),
        rating_tenths: parse_rating_tenths(root),
        certification: certificate_text(root),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn parse_episode(root: Node<'_, '_>) -> EpisodeMetadata {
    EpisodeMetadata {
        ids: parse_ids(root, NfoKind::Episode),
        season: child_text(root, "season").and_then(|s| s.parse::<u16>().ok()),
        episode: child_text(root, "episode").and_then(|s| s.parse::<u16>().ok()),
        title: name_text(root, "title"),
        overview: overview_text(root),
        released: date_text(root, "aired").or_else(|| date_text(root, "premiered")),
        year: child_text(root, "aired")
            .and_then(|s| parse_year(&s))
            .or_else(|| child_text(root, "year").and_then(|s| parse_year(&s)))
            .or_else(|| child_text(root, "premiered").and_then(|s| parse_year(&s))),
        runtime_secs: child_text(root, "runtime").and_then(|s| parse_runtime_secs(&s)),
        rating_tenths: parse_rating_tenths(root),
        credits: parse_credits(root),
        artwork: Vec::new(),
    }
}

fn name_text(node: Node<'_, '_>, tag: &str) -> Option<String> {
    child_text(node, tag).map(|text| cut(&text, MAX_NAME_LETTERS))
}

fn overview_text(root: Node<'_, '_>) -> Option<String> {
    child_text(root, "plot")
        .or_else(|| child_text(root, "outline"))
        .map(|text| cut(&text, MAX_OVERVIEW_LETTERS))
}

fn certificate_text(root: Node<'_, '_>) -> Option<String> {
    child_text(root, "mpaa")
        .or_else(|| child_text(root, "certification"))
        .map(|text| cut(&text, MAX_LABEL_LETTERS))
}

fn genre_texts(root: Node<'_, '_>) -> Vec<String> {
    child_texts(root, "genre")
        .iter()
        .take(MAX_GENRES)
        .map(|genre| cut(genre, MAX_LABEL_LETTERS))
        .collect()
}

fn date_text(root: Node<'_, '_>, tag: &str) -> Option<String> {
    child_text(root, tag).and_then(|text| full_date(&text))
}

fn cut(text: &str, letters: usize) -> String {
    text.chars().take(letters).collect()
}

fn parse_ids(root: Node<'_, '_>, doc_kind: NfoKind) -> ExternalIds {
    let mut tmdb: Option<(u64, bool)> = None;
    let mut imdb: Option<(String, bool)> = None;
    let mut thetvdb: Option<(u64, bool)> = None;
    for node in root.children().filter(|n| n.has_tag_name("uniqueid")) {
        let Some(value) = node_text(node) else {
            continue;
        };
        let is_default = is_default_attr(node);
        let kind = node.attribute("type").unwrap_or("");
        match kind.to_ascii_lowercase().as_str() {
            "tmdb" => {
                if let Some(parsed) = number_id(&value)
                    && should_replace(tmdb.map(|(_, d)| d), is_default)
                {
                    tmdb = Some((parsed, is_default));
                }
            }
            "imdb"
                if is_imdb_id(&value)
                    && should_replace(imdb.as_ref().map(|(_, d)| *d), is_default) =>
            {
                imdb = Some((value, is_default));
            }
            "tvdb" => {
                if let Some(parsed) = number_id(&value)
                    && should_replace(thetvdb.map(|(_, d)| d), is_default)
                {
                    thetvdb = Some((parsed, is_default));
                }
            }
            _ => {}
        }
    }
    let mut ids = ExternalIds {
        tmdb: tmdb.map(|(v, _)| v),
        imdb: imdb.map(|(v, _)| v),
        tvdb: thetvdb.map(|(v, _)| v),
    };
    // Older files have the id in `<id>` only. What a number there stands for is guessed from the kind of the file, so
    // it counts only when no `<uniqueid>` can be used.
    if let Some(legacy) = child_text(root, "id") {
        if is_imdb_id(&legacy) {
            ids.imdb.get_or_insert(legacy);
        } else if ids == ExternalIds::default()
            && let Some(number) = number_id(&legacy)
            // The number of a source that Koma does not use is often repeated here.
            && !root
                .children()
                .filter(|n| n.has_tag_name("uniqueid"))
                .any(|n| node_text(n).and_then(|value| number_id(&value)) == Some(number))
        {
            if matches!(doc_kind, NfoKind::Show) {
                ids.tvdb = Some(number);
            } else {
                ids.tmdb = Some(number);
            }
        }
    }
    ids
}

/// The id that a number stands for; TMDB and `TheTVDB` have none of 0.
fn number_id(value: &str) -> Option<u64> {
    value.parse().ok().filter(|&number| number != 0)
}

fn should_replace(existing_default: Option<bool>, incoming_default: bool) -> bool {
    match existing_default {
        None => true,
        Some(was_default) => incoming_default && !was_default,
    }
}

fn is_default_attr(node: Node<'_, '_>) -> bool {
    node.attribute("default")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
}

// Real ids have nine or ten letters. The limit keeps a file from putting a long text into the database and an address.
const MAX_IMDB_ID_LETTERS: usize = 20;

pub(crate) fn is_imdb_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    (3..=MAX_IMDB_ID_LETTERS).contains(&bytes.len())
        && (bytes[0] == b't' || bytes[0] == b'T')
        && (bytes[1] == b't' || bytes[1] == b'T')
        && bytes[2..].iter().all(u8::is_ascii_digit)
}

fn parse_credits(root: Node<'_, '_>) -> Vec<PersonCredit> {
    let mut out = Vec::new();
    for name in child_texts(root, "director") {
        out.push(PersonCredit {
            name,
            role: CreditRole::Director,
            character: None,
            photo: None,
        });
    }
    for name in child_texts(root, "writer")
        .into_iter()
        .chain(child_texts(root, "credits"))
    {
        out.push(PersonCredit {
            name,
            role: CreditRole::Writer,
            character: None,
            photo: None,
        });
    }
    for actor in root.children().filter(|n| n.has_tag_name("actor")) {
        if let Some(name) = child_text(actor, "name") {
            out.push(PersonCredit {
                name,
                role: CreditRole::Cast,
                character: name_text(actor, "role"),
                photo: None,
            });
        }
    }
    out.truncate(MAX_CREDITS);
    for credit in &mut out {
        credit.name = cut(&credit.name, MAX_NAME_LETTERS);
    }
    out
}

fn parse_rating_tenths(root: Node<'_, '_>) -> Option<u8> {
    let mut first_valid: Option<u8> = None;
    for ratings in root.children().filter(|n| n.has_tag_name("ratings")) {
        for rating in ratings.children().filter(|n| n.has_tag_name("rating")) {
            let max = rating
                .attribute("max")
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(10.0);
            let Some(val) = child_text(rating, "value").and_then(|s| scale_rating(&s, max)) else {
                continue;
            };
            if is_default_attr(rating) {
                return Some(val);
            }
            if first_valid.is_none() {
                first_valid = Some(val);
            }
        }
    }
    first_valid.or_else(|| child_text(root, "rating").and_then(|s| scale_rating(&s, 10.0)))
}

fn scale_rating(text: &str, max: f64) -> Option<u8> {
    let val = text.parse::<f64>().ok()?;
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let normalized = (val / max * 10.0).min(10.0);
    let scaled = (normalized * 10.0).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded above: `scaled` is finite and clamped to `[0.0, 100.0]`.
    // 0 stands for no rating, and must not hide one of TMDB.
    Some(scaled as u8).filter(|&tenths| tenths > 0)
}

fn parse_year(text: &str) -> Option<u16> {
    if !text.is_ascii() || (text.len() != 4 && text.as_bytes().get(4) != Some(&b'-')) {
        return None;
    }
    let year = text[..4].parse::<u16>().ok()?;
    (1888..=2100).contains(&year).then_some(year)
}

fn parse_runtime_secs(text: &str) -> Option<u32> {
    let mins = text.parse::<u32>().ok()?;
    (mins > 0).then(|| mins.saturating_mul(60))
}

fn child_text(parent: Node<'_, '_>, tag: &str) -> Option<String> {
    parent
        .children()
        .filter(|n| n.has_tag_name(tag))
        .find_map(node_text)
}

fn child_texts(parent: Node<'_, '_>, tag: &str) -> Vec<String> {
    parent
        .children()
        .filter(|n| n.has_tag_name(tag))
        .filter_map(node_text)
        .collect()
}

fn node_text(node: Node<'_, '_>) -> Option<String> {
    let mut combined = String::new();
    for part in node
        .children()
        .filter(Node::is_text)
        .filter_map(|c| c.text())
    {
        combined.push_str(part);
    }
    let trimmed = combined.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_one(bytes: &[u8]) -> Result<NfoDocument, MetadataError> {
        parse_nfo(bytes).map(|mut documents| {
            assert_eq!(documents.len(), 1);
            documents.remove(0)
        })
    }

    #[test]
    fn parses_movie_nfo_document() {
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
        let parsed = parse_one(movie).unwrap();
        assert!(format!("{parsed:?}").starts_with("Film("));
        assert_eq!(
            parsed,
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
                released: Some("1994-11-05".to_owned()),
                runtime_secs: Some(6120),
                genres: vec!["Drama".to_owned(), "Mystery".to_owned()],
                rating_tenths: Some(83),
                certification: Some("PG-13".to_owned()),
                credits: vec![
                    PersonCredit {
                        name: "Ada Director".to_owned(),
                        role: CreditRole::Director,
                        character: None,
                        photo: None
                    },
                    PersonCredit {
                        name: "Ben Writer".to_owned(),
                        role: CreditRole::Writer,
                        character: None,
                        photo: None
                    },
                    PersonCredit {
                        name: "Cara Credits".to_owned(),
                        role: CreditRole::Writer,
                        character: None,
                        photo: None
                    },
                    PersonCredit {
                        name: "Dana Lead".to_owned(),
                        role: CreditRole::Cast,
                        character: Some("Keeper".to_owned()),
                        photo: None
                    },
                ],
                artwork: Vec::new(),
            })
        );
    }

    fn titles(documents: &[NfoDocument]) -> Vec<Option<&str>> {
        documents
            .iter()
            .map(|document| match document {
                NfoDocument::Film(film) => film.title.as_deref(),
                NfoDocument::Show(show) => show.title.as_deref(),
                NfoDocument::Episode(episode) => episode.title.as_deref(),
            })
            .collect()
    }

    fn episode(number: u16, title: &str) -> String {
        format!(
            "<episodedetails><title>{title}</title><season>1</season><episode>{number}</episode></episodedetails>"
        )
    }

    #[test]
    fn nfo_files_give_the_date() {
        let released = |xml: &str| match parse_one(xml.as_bytes()).unwrap() {
            NfoDocument::Film(film) => film.released,
            NfoDocument::Show(show) => show.released,
            NfoDocument::Episode(episode) => episode.released,
        };
        let both = "<premiered>2001-02-03</premiered><aired>2004-05-06</aired>";
        for root in ["movie", "tvshow"] {
            assert_eq!(
                released(&format!("<{root}>{both}</{root}>")).as_deref(),
                Some("2001-02-03")
            );
            assert_eq!(
                released(&format!("<{root}><aired>2004-05-06</aired></{root}>")),
                None
            );
            assert_eq!(
                released(&format!("<{root}><premiered>2001</premiered></{root}>")),
                None
            );
        }
        let episode = |inner: &str| released(&format!("<episodedetails>{inner}</episodedetails>"));
        assert_eq!(episode(both).as_deref(), Some("2004-05-06"));
        assert_eq!(
            episode("<premiered>2001-02-03</premiered>").as_deref(),
            Some("2001-02-03")
        );
        assert_eq!(
            episode("<aired>2004</aired><premiered>2001-02-03</premiered>").as_deref(),
            Some("2001-02-03")
        );
        assert_eq!(episode("<aired>2004</aired>"), None);
    }

    #[test]
    fn a_file_with_two_episodes_gives_both() {
        let two = format!("{}\n{}", episode(2, "Second"), episode(1, "First"));
        let with_declaration = format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\" ?>\n{two}"
        );
        let with_space = format!(" \n<?xml version=\"1.0\"?>{two}");
        for xml in [&two, &with_declaration, &with_space] {
            let documents = parse_nfo(xml.as_bytes()).unwrap();
            assert_eq!(titles(&documents), [Some("Second"), Some("First")]);
        }
        // Children with other names are left out.
        let mixed = format!(
            "<note/>{}<movie><title>Film</title></movie>",
            episode(1, "One")
        );
        let documents = parse_nfo(mixed.as_bytes()).unwrap();
        assert_eq!(titles(&documents), [Some("One"), Some("Film")]);
        assert_eq!(
            documents[1],
            NfoDocument::Film(FilmMetadata {
                title: Some("Film".to_owned()),
                ..FilmMetadata::default()
            })
        );
        // A show among them is one of the documents too.
        let shows = "<tvshow><title>A</title></tvshow><tvshow><title>B</title></tvshow>";
        assert_eq!(
            titles(&parse_nfo(shows.as_bytes()).unwrap()),
            [Some("A"), Some("B")]
        );
    }

    #[test]
    fn films_inside_movies_are_read() {
        let film = |title: &str| format!("<movie><title>{title}</title></movie>");
        let one = format!("<movies>{}</movies>", film("Zulu"));
        assert_eq!(titles(&parse_nfo(one.as_bytes()).unwrap()), [Some("Zulu")]);
        let two = format!(
            "<movies>{}<tvshow/>{}</movies>",
            film("Zulu"),
            film("Alpha")
        );
        assert_eq!(
            titles(&parse_nfo(two.as_bytes()).unwrap()),
            [Some("Zulu"), Some("Alpha")]
        );
        for none in ["<movies/>", "<movies><tvshow/></movies>"] {
            assert_eq!(parse_nfo(none.as_bytes()), Err(MetadataError::InvalidNfo));
        }
    }

    #[test]
    fn long_texts_are_cut() {
        // Two, three and four bytes for each letter.
        let long = |letter: char, count: usize| letter.to_string().repeat(count);
        for extra in [0, 1] {
            let title = long('é', 500 + extra);
            let overview = long('€', 10_000 + extra);
            let certificate = long('𝄞', 100 + extra);
            let xml = format!(
                "<movie><title>{title}</title><originaltitle>{title}</originaltitle>\
                 <tagline>{title}</tagline><plot>{overview}</plot><mpaa>{certificate}</mpaa>\
                 <genre>{certificate}</genre><director>{title}</director>\
                 <writer>{title}</writer><actor><name>{title}</name><role>{title}</role></actor></movie>"
            );
            let film = parse_film(Document::parse(&xml).unwrap().root_element());
            let name = Some(long('é', 500));
            assert_eq!(film.title, name);
            assert_eq!(film.original_title, name);
            assert_eq!(film.tagline, name);
            assert_eq!(film.overview, Some(long('€', 10_000)));
            assert_eq!(film.certification, Some(long('𝄞', 100)));
            assert_eq!(film.genres, [long('𝄞', 100)]);
            let names: Vec<_> = film.credits.iter().map(|c| Some(c.name.clone())).collect();
            assert_eq!(names, [name.clone(), name.clone(), name.clone()]);
            assert_eq!(film.credits[2].character, name);

            let show = format!(
                "<tvshow><title>{title}</title><originaltitle>{title}</originaltitle>\
                 <outline>{overview}</outline><certification>{certificate}</certification></tvshow>"
            );
            let show = parse_show(Document::parse(&show).unwrap().root_element());
            assert_eq!(show.title, name);
            assert_eq!(show.original_title, name);
            assert_eq!(show.overview, Some(long('€', 10_000)));
            assert_eq!(show.certification, Some(long('𝄞', 100)));

            let episode = format!(
                "<episodedetails><title>{title}</title><plot>{overview}</plot></episodedetails>"
            );
            let episode = parse_episode(Document::parse(&episode).unwrap().root_element());
            assert_eq!(episode.title, name);
            assert_eq!(episode.overview, Some(long('€', 10_000)));
        }
    }

    #[test]
    fn long_lists_are_cut() {
        for extra in [0, 1] {
            let genres = (0..32 + extra)
                .rev()
                .map(|number| format!("<genre>g{number}</genre>"))
                .collect::<Vec<_>>()
                .concat();
            let actors = (0..199 + extra)
                .rev()
                .map(|number| format!("<actor><name>a{number}</name></actor>"))
                .collect::<Vec<_>>()
                .concat();
            let xml = format!("<movie>{genres}<director>d</director>{actors}</movie>");
            let film = parse_film(Document::parse(&xml).unwrap().root_element());
            assert_eq!(film.genres.len(), 32);
            assert_eq!(film.genres[0], format!("g{}", 31 + extra));
            assert_eq!(film.credits.len(), 200);
            assert_eq!(film.credits[0].name, "d");
            assert_eq!(film.credits[199].name, format!("a{extra}"));
        }
    }

    #[test]
    fn a_web_address_after_the_document_is_ignored() {
        let address = "https://example.test/title?id=1&language=en";
        let one = format!("<movie><title>Film</title></movie>\n{address}\n");
        assert_eq!(titles(&parse_nfo(one.as_bytes()).unwrap()), [Some("Film")]);
        let two = format!("{}{}\n{address}", episode(1, "A"), episode(2, "B"));
        assert_eq!(
            titles(&parse_nfo(two.as_bytes()).unwrap()),
            [Some("A"), Some("B")]
        );
        assert_eq!(
            parse_nfo(address.as_bytes()),
            Err(MetadataError::InvalidNfo)
        );
    }

    #[test]
    fn a_dtd_is_refused_in_both_forms() {
        let dtd = "<!DOCTYPE movie [<!ENTITY x 'y'>]>";
        let single = format!("{dtd}<movie/>");
        let several = format!("{dtd}{}{}", episode(1, "A"), episode(2, "B"));
        for xml in [&single, &several] {
            assert_eq!(parse_nfo(xml.as_bytes()), Err(MetadataError::NfoLimit));
        }
        // One between the documents is not XML at all.
        let between = format!("{}{dtd}{}", episode(1, "&x;"), episode(2, "B"));
        assert_eq!(
            parse_nfo(between.as_bytes()),
            Err(MetadataError::InvalidNfo)
        );
    }

    #[test]
    fn limits_count_for_all_documents() {
        let limit = Err(MetadataError::NfoLimit);
        let pad = |count: usize| "<a/>".repeat(count);
        let half = usize::try_from(MAX_XML_NODES).unwrap() / 2;
        let too_many = format!("<movie>{}</movie><movie>{}</movie>", pad(half), pad(half));
        assert_eq!(parse_nfo(too_many.as_bytes()), limit);

        let nested = |levels: usize| {
            format!(
                "<movie/><movie>{}{}</movie>",
                "<a>".repeat(levels - 1),
                "</a>".repeat(levels - 1)
            )
        };
        assert_eq!(
            parse_nfo(nested(MAX_XML_DEPTH).as_bytes()).unwrap().len(),
            2
        );
        assert_eq!(parse_nfo(nested(MAX_XML_DEPTH + 1).as_bytes()), limit);
        // Also in what is left out.
        let other = format!(
            "<movie/><x>{}{}</x>",
            "<a>".repeat(MAX_XML_DEPTH),
            "</a>".repeat(MAX_XML_DEPTH)
        );
        assert_eq!(parse_nfo(other.as_bytes()), limit);

        let attributes = (0..=MAX_XML_ATTRIBUTES)
            .map(|number| format!(" a{number}=\"\""))
            .collect::<Vec<_>>()
            .concat();
        let many = format!("<movie/><movie{attributes}/>");
        assert_eq!(parse_nfo(many.as_bytes()), limit);

        let mut long = b"<movie/><movie/>".to_vec();
        long.resize(MAX_NFO_BYTES + 1, b' ');
        assert_eq!(parse_nfo(&long), limit);
    }

    #[test]
    fn many_namespaces_are_refused_before_parsing() {
        // Every element that declares a namespace copies all that it inherits, so that a small file takes hundreds of
        // megabytes. One shape nests such elements, however deep: the file need not even be complete.
        let deep: String = (0..=MAX_XML_NAMESPACES)
            .map(|number| format!("<a xmlns:n{number}='u'>"))
            .collect::<Vec<_>>()
            .concat();
        assert_eq!(parse_nfo(deep.as_bytes()), Err(MetadataError::NfoLimit));
        // The other stays within the depth limit: many namespaces above many elements that declare one.
        let declarations: String = (0..40)
            .map(|number| format!(" xmlns:n{number}='u'"))
            .collect::<Vec<_>>()
            .concat();
        let wide = format!(
            "<movie{declarations}>{}</movie>",
            "<a xmlns:m='u'/>".repeat(40)
        );
        assert_eq!(parse_nfo(wide.as_bytes()), Err(MetadataError::NfoLimit));
        // At the limit and one more, also when the documents stand one after another.
        assert_eq!(MAX_XML_NAMESPACES, 64);
        let children = |count: usize| "<a xmlns:m='u'/>".repeat(count);
        let at = format!("<movie>{}</movie>", children(MAX_XML_NAMESPACES));
        assert_eq!(parse_nfo(at.as_bytes()).unwrap().len(), 1);
        let over = format!("<movie>{}</movie>", children(MAX_XML_NAMESPACES + 1));
        assert_eq!(parse_nfo(over.as_bytes()), Err(MetadataError::NfoLimit));
        let two = format!(
            "<movie>{}</movie><movie/>",
            children(MAX_XML_NAMESPACES + 1)
        );
        assert_eq!(parse_nfo(two.as_bytes()), Err(MetadataError::NfoLimit));
    }

    fn ids_of(kind: &str, content: &str) -> (Option<u64>, Option<String>, Option<u64>) {
        let nfo = format!("<{kind}>{content}</{kind}>");
        let ids = match parse_one(nfo.as_bytes()).unwrap() {
            NfoDocument::Film(film) => film.ids,
            NfoDocument::Show(show) => show.ids,
            NfoDocument::Episode(episode) => episode.ids,
        };
        (ids.tmdb, ids.imdb, ids.tvdb)
    }

    #[test]
    fn the_number_of_another_uniqueid_is_not_read_from_id() {
        // The number is that of a source that Koma does not use, so it stands for nothing at TheTVDB or TMDB.
        for other in ["tvmaze", "imdb"] {
            let ids =
                format!(r#"<uniqueid type="{other}" default="true">82</uniqueid><id>82</id>"#);
            for kind in ["tvshow", "movie"] {
                assert_eq!(ids_of(kind, &ids), (None, None, None), "{other} {kind}");
            }
        }
        // Each of them counts, not the first or the default one only.
        let second = r#"<uniqueid type="tvmaze" default="true">7</uniqueid>
            <uniqueid type="anidb">82</uniqueid><id>82</id>"#;
        assert_eq!(ids_of("tvshow", second), (None, None, None));
    }

    #[test]
    fn an_id_of_zero_is_none() {
        for kind in ["movie", "tvshow", "episodedetails"] {
            let zero =
                r#"<uniqueid type="tmdb">0</uniqueid><uniqueid type="tvdb">0</uniqueid><id>0</id>"#;
            assert_eq!(ids_of(kind, zero), (None, None, None), "{kind}");
        }
        // A zero does not push out an id, also when it is marked as the default.
        let kept = r#"<uniqueid type="tmdb">5</uniqueid><uniqueid type="tmdb" default="true">0</uniqueid>
            <uniqueid type="tvdb">6</uniqueid><uniqueid type="tvdb" default="true">0</uniqueid>"#;
        assert_eq!(ids_of("movie", kept), (Some(5), None, Some(6)));
    }

    #[test]
    fn a_numeric_id_counts_only_without_a_usable_uniqueid() {
        let same_number = r#"<uniqueid type="tmdb">1399</uniqueid><id>1399</id>"#;
        assert_eq!(ids_of("tvshow", same_number), (Some(1399), None, None));
        let imdb = r#"<uniqueid type="imdb">tt0000001</uniqueid><id>123</id>"#;
        let found = (None, Some("tt0000001".to_owned()), None);
        assert_eq!(ids_of("tvshow", imdb), found);
        assert_eq!(ids_of("movie", imdb), found);
        let other_number = r#"<uniqueid type="tvdb">12</uniqueid><id>123</id>"#;
        assert_eq!(ids_of("movie", other_number), (None, None, Some(12)));
        // None of these can be used, so the number is all there is.
        let unusable = r#"<uniqueid type="tmdb">x</uniqueid><uniqueid type="imdb">12</uniqueid>
            <uniqueid type="other">7</uniqueid><id>81189</id>"#;
        assert_eq!(ids_of("tvshow", unusable), (None, None, Some(81189)));
        assert_eq!(ids_of("movie", unusable), (Some(81189), None, None));
    }

    #[test]
    fn a_file_without_a_known_document_is_invalid() {
        for xml in [
            "",
            "text",
            "<unknown/>",
            "<a/><b/>",
            "<musicvideo/><album/>",
            "<movie><title>open</title>",
        ] {
            assert_eq!(
                parse_nfo(xml.as_bytes()),
                Err(MetadataError::InvalidNfo),
                "{xml}"
            );
        }
    }

    #[test]
    fn parses_show_nfo_document() {
        let show = b"<tvshow>
            <title>Static Bloom</title>
            <outline><![CDATA[Fallback outline]]></outline>
            <year>2021</year>
            <rating>7.4</rating>
            <certification>TV-14</certification>
            <id>tt7654321</id>
        </tvshow>";
        assert_eq!(
            parse_one(show).unwrap(),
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

        let show_tvdb_id = b"<tvshow><id>81189</id></tvshow>";
        assert_eq!(
            parse_one(show_tvdb_id).unwrap(),
            NfoDocument::Show(ShowMetadata {
                ids: ExternalIds {
                    tmdb: None,
                    imdb: None,
                    tvdb: Some(81189)
                },
                ..ShowMetadata::default()
            })
        );
    }

    #[test]
    fn parses_uniqueid_defaults_ratings_defaults_and_comments() {
        let xml = b"<movie>
            <title/><title>Glass <!-- inline -->Harbour</title>
            <uniqueid type=\"tmdb\">111</uniqueid>
            <uniqueid type=\"tmdb\" default=\"true\">222</uniqueid>
            <uniqueid type=\"tmdb\" default=\"true\">invalid</uniqueid>
            <uniqueid type=\"tmdb\" default=\"true\">333</uniqueid>
            <uniqueid type=\"imdb\">tt001</uniqueid>
            <uniqueid type=\"imdb\" default=\"true\">TT002</uniqueid>
            <uniqueid type=\"tvdb\">10</uniqueid>
            <uniqueid type=\"tvdb\" default=\"true\">20</uniqueid>
            <id>tt009</id>
            <ratings>
                <rating name=\"empty\"></rating>
                <rating name=\"imdb\"><value>7.5</value></rating>
                <rating name=\"stars\" max=\"5\" default=\"true\"><value>4.2</value></rating>
            </ratings>
        </movie>";
        assert_eq!(
            parse_one(xml).unwrap(),
            NfoDocument::Film(FilmMetadata {
                ids: ExternalIds {
                    tmdb: Some(222),
                    imdb: Some("TT002".to_owned()),
                    tvdb: Some(20),
                },
                title: Some("Glass Harbour".to_owned()),
                rating_tenths: Some(84),
                ..FilmMetadata::default()
            })
        );
        // Malformed IMDb legacy id is ignored; non-default rating after empty rating is picked.
        let xml2 = b"<movie>
            <title><!-- leading -->Title</title>
            <id>ttbad</id>
            <ratings>
                <rating name=\"empty\"></rating>
                <rating name=\"first\" max=\"0\"><value>6.1</value></rating>
                <rating name=\"second\"><value>9.0</value></rating>
            </ratings>
        </movie>";
        assert_eq!(
            parse_one(xml2).unwrap(),
            NfoDocument::Film(FilmMetadata {
                title: Some("Title".to_owned()),
                rating_tenths: Some(61),
                ..FilmMetadata::default()
            })
        );
        let episode_year = b"<episodedetails><year>2022</year></episodedetails>";
        assert_eq!(
            parse_one(episode_year).unwrap(),
            NfoDocument::Episode(EpisodeMetadata {
                year: Some(2022),
                ..EpisodeMetadata::default()
            })
        );
        let episode_premiered =
            b"<episodedetails><premiered>2023-05-01</premiered></episodedetails>";
        assert_eq!(
            parse_one(episode_premiered).unwrap(),
            NfoDocument::Episode(EpisodeMetadata {
                year: Some(2023),
                released: Some("2023-05-01".to_owned()),
                ..EpisodeMetadata::default()
            })
        );
        assert_eq!(
            parse_one(b"<tvshow><uniqueid type=\"tvdb\">12</uniqueid><id>99</id></tvshow>")
                .unwrap(),
            NfoDocument::Show(ShowMetadata {
                ids: ExternalIds {
                    tmdb: None,
                    imdb: None,
                    tvdb: Some(12),
                },
                ..ShowMetadata::default()
            })
        );
        assert!(!is_imdb_id("tt"));
        assert!(!is_imdb_id("tt12a"));
        assert!(is_imdb_id("tt123"));
        assert!(is_imdb_id("TT123"));
        assert!(is_imdb_id(&format!("tt{}", "1".repeat(18))));
        assert!(!is_imdb_id(&format!("tt{}", "1".repeat(19))));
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
            parse_one(episode).unwrap(),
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
                released: Some("2021-01-15".to_owned()),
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
            parse_one(&exact_max).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        let too_big = vec![b' '; MAX_NFO_BYTES + 1];
        assert_eq!(parse_one(&too_big), Err(MetadataError::NfoLimit));

        let dtd = b"<!DOCTYPE movie [<!ENTITY x 'y'>]><movie><title>&x;</title></movie>";
        assert_eq!(parse_one(dtd), Err(MetadataError::NfoLimit));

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
            parse_one(nested(MAX_XML_DEPTH).as_bytes()),
            Err(MetadataError::InvalidNfo) // passes depth check, rejected as unknown root
        );
        assert_eq!(
            parse_one(nested(MAX_XML_DEPTH + 1).as_bytes()),
            Err(MetadataError::NfoLimit)
        );
        assert_eq!(
            parse_one(nested(MAX_XML_DEPTH + 2).as_bytes()),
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
            parse_one(with_attrs(MAX_XML_ATTRIBUTES).as_bytes()).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(
            parse_one(with_attrs(MAX_XML_ATTRIBUTES + 1).as_bytes()),
            Err(MetadataError::NfoLimit)
        );
        assert_eq!(
            parse_one(with_attrs(MAX_XML_ATTRIBUTES + 2).as_bytes()),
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
            parse_one(two_tags.as_bytes()).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );

        let mut too_many_nodes = String::from("<movie>");
        for _ in 0..MAX_XML_NODES {
            too_many_nodes.push_str("<a/>");
        }
        too_many_nodes.push_str("</movie>");
        assert_eq!(
            parse_one(too_many_nodes.as_bytes()),
            Err(MetadataError::NfoLimit)
        );

        assert_eq!(parse_one(&[0xff, 0xfe]), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_one(b"<movie>"), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_one(b"<unknown/>"), Err(MetadataError::InvalidNfo));
        assert_eq!(parse_one(b"<!-- unclosed"), Err(MetadataError::InvalidNfo));
        assert_eq!(
            parse_one(b"<![CDATA[ unclosed"),
            Err(MetadataError::InvalidNfo)
        );
        assert_eq!(parse_one(b"<?pi unclosed"), Err(MetadataError::InvalidNfo));
    }

    #[test]
    fn an_unfinished_construct_behind_the_last_bracket_is_invalid() {
        for unclosed in [
            &b"<!-- a> unclosed"[..],
            b"<![CDATA[ a> unclosed",
            b"<?pi a> unclosed",
        ] {
            assert_eq!(parse_nfo(unclosed), Err(MetadataError::InvalidNfo));
        }
        assert_eq!(
            parse_one(b"<movie attr=\">"),
            Err(MetadataError::InvalidNfo)
        );
        assert_eq!(
            parse_one(b"<movie attr=\"1"),
            Err(MetadataError::InvalidNfo)
        );
    }

    #[test]
    fn handles_edge_case_years_runtimes_and_ratings() {
        let show_premiered = b"<tvshow><premiered>2019-06-01</premiered></tvshow>";
        assert_eq!(
            parse_one(show_premiered).unwrap(),
            NfoDocument::Show(ShowMetadata {
                year: Some(2019),
                released: Some("2019-06-01".to_owned()),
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
            parse_one(edge).unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(parse_year("2025"), Some(2025));
        assert_eq!(parse_year("2025-01-02"), Some(2025));
        assert_eq!(parse_year("20249"), None);
        assert_eq!(parse_year("abcd"), None);
        assert_eq!(parse_year("22"), None);
        assert_eq!(parse_runtime_secs("not-a-number"), None);
        assert_eq!(
            parse_one(b"<movie><rating>NaN</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        assert_eq!(
            parse_one(b"<movie><rating>abc</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        // 0 stands for no rating.
        assert_eq!(
            parse_one(b"<movie><rating>0.0</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata::default())
        );
        let unrated = br#"<movie><ratings><rating default="true"><value>0</value></rating>
            <rating><value>6.0</value></rating></ratings></movie>"#;
        assert_eq!(
            parse_one(unrated).unwrap(),
            NfoDocument::Film(FilmMetadata {
                rating_tenths: Some(60),
                ..FilmMetadata::default()
            })
        );
        assert_eq!(
            parse_one(b"<movie><rating>15.0</rating></movie>").unwrap(),
            NfoDocument::Film(FilmMetadata {
                rating_tenths: Some(100),
                ..FilmMetadata::default()
            })
        );
    }
}
