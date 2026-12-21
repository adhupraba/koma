//! Sidecar subtitle file matching.

use std::collections::HashSet;

/// Subtitle file formats recognised for sidecar files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SubtitleFormat {
    /// `SubRip` (`.srt`).
    Srt,
    /// Advanced `SubStation Alpha` (`.ass`).
    Ass,
    /// `SubStation Alpha` (`.ssa`).
    Ssa,
    /// `WebVTT` (`.vtt`).
    WebVtt,
    /// `TTML` (`.ttml` or `.dfxp`).
    Ttml,
    /// `MicroDVD` (`.sub`).
    MicroDvd,
}

impl SubtitleFormat {
    /// Maps a file extension to its subtitle format, ignoring ASCII case.
    ///
    /// The extension may be given with or without a leading dot. `.ttml` and `.dfxp` both map
    /// to [`SubtitleFormat::Ttml`], and `.sub` maps to [`SubtitleFormat::MicroDvd`] (the caller
    /// still checks whether the file is `MicroDVD`). Unknown extensions, including `.idx`, return
    /// `None`.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.strip_prefix('.').unwrap_or(extension);
        if extension.eq_ignore_ascii_case("srt") {
            Some(Self::Srt)
        } else if extension.eq_ignore_ascii_case("ass") {
            Some(Self::Ass)
        } else if extension.eq_ignore_ascii_case("ssa") {
            Some(Self::Ssa)
        } else if extension.eq_ignore_ascii_case("vtt") {
            Some(Self::WebVtt)
        } else if extension.eq_ignore_ascii_case("ttml") || extension.eq_ignore_ascii_case("dfxp") {
            Some(Self::Ttml)
        } else if extension.eq_ignore_ascii_case("sub") {
            Some(Self::MicroDvd)
        } else {
            None
        }
    }
}

/// A subtitle file next to a film that matches a sidecar naming pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SidecarTrack {
    /// The relative file name: `<entry>` for the film folder, or `<actual folder>/<entry>` for a
    /// `Subs` folder.
    pub name: String,
    /// The BCP 47 primary subtag of the language encoded in the name, if known.
    pub language: Option<String>,
    /// Whether the name marks the track as forced.
    pub forced: bool,
    /// Whether the name marks the track as hearing-impaired (`SDH` or `HI`).
    pub hearing_impaired: bool,
    /// The subtitle format selected by the file extension.
    pub format: SubtitleFormat,
}

/// Video file extensions whose stems are not claimed by an unmatched subtitle fallback.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mpg", "mpeg", "wmv", "flv", "ogv",
    "3gp",
];

struct LanguageRow {
    code: &'static str,
    bibliographic: &'static str,
    terminologic: &'static str,
    names: &'static [&'static str],
}

// Language table source: ISO 639-2 registration authority list, checked 2026-12-20.
// Every ISO 639-1 language with its ISO 639-2/B (bibliographic), ISO 639-2/T (terminologic)
// code and English name(s). ISO 639-2/B tokens map to their ISO 639-2/T partner before lookup;
// the output is the BCP 47 primary subtag (the ISO 639-1 code where one exists, else 639-2/T).
const LANGUAGES: &[LanguageRow] = &[
    LanguageRow {
        code: "aa",
        bibliographic: "aar",
        terminologic: "aar",
        names: &["Afar"],
    },
    LanguageRow {
        code: "ab",
        bibliographic: "abk",
        terminologic: "abk",
        names: &["Abkhazian"],
    },
    LanguageRow {
        code: "ae",
        bibliographic: "ave",
        terminologic: "ave",
        names: &["Avestan"],
    },
    LanguageRow {
        code: "af",
        bibliographic: "afr",
        terminologic: "afr",
        names: &["Afrikaans"],
    },
    LanguageRow {
        code: "ak",
        bibliographic: "aka",
        terminologic: "aka",
        names: &["Akan"],
    },
    LanguageRow {
        code: "am",
        bibliographic: "amh",
        terminologic: "amh",
        names: &["Amharic"],
    },
    LanguageRow {
        code: "an",
        bibliographic: "arg",
        terminologic: "arg",
        names: &["Aragonese"],
    },
    LanguageRow {
        code: "ar",
        bibliographic: "ara",
        terminologic: "ara",
        names: &["Arabic"],
    },
    LanguageRow {
        code: "as",
        bibliographic: "asm",
        terminologic: "asm",
        names: &["Assamese"],
    },
    LanguageRow {
        code: "av",
        bibliographic: "ava",
        terminologic: "ava",
        names: &["Avaric"],
    },
    LanguageRow {
        code: "ay",
        bibliographic: "aym",
        terminologic: "aym",
        names: &["Aymara"],
    },
    LanguageRow {
        code: "az",
        bibliographic: "aze",
        terminologic: "aze",
        names: &["Azerbaijani"],
    },
    LanguageRow {
        code: "ba",
        bibliographic: "bak",
        terminologic: "bak",
        names: &["Bashkir"],
    },
    LanguageRow {
        code: "be",
        bibliographic: "bel",
        terminologic: "bel",
        names: &["Belarusian"],
    },
    LanguageRow {
        code: "bg",
        bibliographic: "bul",
        terminologic: "bul",
        names: &["Bulgarian"],
    },
    LanguageRow {
        code: "bh",
        bibliographic: "bih",
        terminologic: "bih",
        names: &["Bihari", "Bihari languages"],
    },
    LanguageRow {
        code: "bi",
        bibliographic: "bis",
        terminologic: "bis",
        names: &["Bislama"],
    },
    LanguageRow {
        code: "bm",
        bibliographic: "bam",
        terminologic: "bam",
        names: &["Bambara"],
    },
    LanguageRow {
        code: "bn",
        bibliographic: "ben",
        terminologic: "ben",
        names: &["Bengali"],
    },
    LanguageRow {
        code: "bo",
        bibliographic: "tib",
        terminologic: "bod",
        names: &["Tibetan"],
    },
    LanguageRow {
        code: "br",
        bibliographic: "bre",
        terminologic: "bre",
        names: &["Breton"],
    },
    LanguageRow {
        code: "bs",
        bibliographic: "bos",
        terminologic: "bos",
        names: &["Bosnian"],
    },
    LanguageRow {
        code: "ca",
        bibliographic: "cat",
        terminologic: "cat",
        names: &["Catalan"],
    },
    LanguageRow {
        code: "ce",
        bibliographic: "che",
        terminologic: "che",
        names: &["Chechen"],
    },
    LanguageRow {
        code: "ch",
        bibliographic: "cha",
        terminologic: "cha",
        names: &["Chamorro"],
    },
    LanguageRow {
        code: "co",
        bibliographic: "cos",
        terminologic: "cos",
        names: &["Corsican"],
    },
    LanguageRow {
        code: "cr",
        bibliographic: "cre",
        terminologic: "cre",
        names: &["Cree"],
    },
    LanguageRow {
        code: "cs",
        bibliographic: "cze",
        terminologic: "ces",
        names: &["Czech"],
    },
    LanguageRow {
        code: "cu",
        bibliographic: "chu",
        terminologic: "chu",
        names: &["Church Slavic", "Old Church Slavonic"],
    },
    LanguageRow {
        code: "cv",
        bibliographic: "chv",
        terminologic: "chv",
        names: &["Chuvash"],
    },
    LanguageRow {
        code: "cy",
        bibliographic: "wel",
        terminologic: "cym",
        names: &["Welsh"],
    },
    LanguageRow {
        code: "da",
        bibliographic: "dan",
        terminologic: "dan",
        names: &["Danish"],
    },
    LanguageRow {
        code: "de",
        bibliographic: "ger",
        terminologic: "deu",
        names: &["German"],
    },
    LanguageRow {
        code: "dv",
        bibliographic: "div",
        terminologic: "div",
        names: &["Divehi", "Dhivehi", "Maldivian"],
    },
    LanguageRow {
        code: "dz",
        bibliographic: "dzo",
        terminologic: "dzo",
        names: &["Dzongkha"],
    },
    LanguageRow {
        code: "ee",
        bibliographic: "ewe",
        terminologic: "ewe",
        names: &["Ewe"],
    },
    LanguageRow {
        code: "el",
        bibliographic: "gre",
        terminologic: "ell",
        names: &["Greek"],
    },
    LanguageRow {
        code: "en",
        bibliographic: "eng",
        terminologic: "eng",
        names: &["English"],
    },
    LanguageRow {
        code: "eo",
        bibliographic: "epo",
        terminologic: "epo",
        names: &["Esperanto"],
    },
    LanguageRow {
        code: "es",
        bibliographic: "spa",
        terminologic: "spa",
        names: &["Spanish", "Castilian"],
    },
    LanguageRow {
        code: "et",
        bibliographic: "est",
        terminologic: "est",
        names: &["Estonian"],
    },
    LanguageRow {
        code: "eu",
        bibliographic: "baq",
        terminologic: "eus",
        names: &["Basque"],
    },
    LanguageRow {
        code: "fa",
        bibliographic: "per",
        terminologic: "fas",
        names: &["Persian"],
    },
    LanguageRow {
        code: "ff",
        bibliographic: "ful",
        terminologic: "ful",
        names: &["Fulah"],
    },
    LanguageRow {
        code: "fi",
        bibliographic: "fin",
        terminologic: "fin",
        names: &["Finnish"],
    },
    LanguageRow {
        code: "fj",
        bibliographic: "fij",
        terminologic: "fij",
        names: &["Fijian"],
    },
    LanguageRow {
        code: "fo",
        bibliographic: "fao",
        terminologic: "fao",
        names: &["Faroese"],
    },
    LanguageRow {
        code: "fr",
        bibliographic: "fre",
        terminologic: "fra",
        names: &["French"],
    },
    LanguageRow {
        code: "fy",
        bibliographic: "fry",
        terminologic: "fry",
        names: &["Western Frisian"],
    },
    LanguageRow {
        code: "ga",
        bibliographic: "gle",
        terminologic: "gle",
        names: &["Irish"],
    },
    LanguageRow {
        code: "gd",
        bibliographic: "gla",
        terminologic: "gla",
        names: &["Scottish Gaelic", "Gaelic"],
    },
    LanguageRow {
        code: "gl",
        bibliographic: "glg",
        terminologic: "glg",
        names: &["Galician"],
    },
    LanguageRow {
        code: "gn",
        bibliographic: "grn",
        terminologic: "grn",
        names: &["Guarani"],
    },
    LanguageRow {
        code: "gu",
        bibliographic: "guj",
        terminologic: "guj",
        names: &["Gujarati"],
    },
    LanguageRow {
        code: "gv",
        bibliographic: "glv",
        terminologic: "glv",
        names: &["Manx"],
    },
    LanguageRow {
        code: "ha",
        bibliographic: "hau",
        terminologic: "hau",
        names: &["Hausa"],
    },
    LanguageRow {
        code: "he",
        bibliographic: "heb",
        terminologic: "heb",
        names: &["Hebrew"],
    },
    LanguageRow {
        code: "hi",
        bibliographic: "hin",
        terminologic: "hin",
        names: &["Hindi"],
    },
    LanguageRow {
        code: "ho",
        bibliographic: "hmo",
        terminologic: "hmo",
        names: &["Hiri Motu"],
    },
    LanguageRow {
        code: "hr",
        bibliographic: "hrv",
        terminologic: "hrv",
        names: &["Croatian"],
    },
    LanguageRow {
        code: "ht",
        bibliographic: "hat",
        terminologic: "hat",
        names: &["Haitian"],
    },
    LanguageRow {
        code: "hu",
        bibliographic: "hun",
        terminologic: "hun",
        names: &["Hungarian"],
    },
    LanguageRow {
        code: "hy",
        bibliographic: "arm",
        terminologic: "hye",
        names: &["Armenian"],
    },
    LanguageRow {
        code: "hz",
        bibliographic: "her",
        terminologic: "her",
        names: &["Herero"],
    },
    LanguageRow {
        code: "ia",
        bibliographic: "ina",
        terminologic: "ina",
        names: &["Interlingua"],
    },
    LanguageRow {
        code: "id",
        bibliographic: "ind",
        terminologic: "ind",
        names: &["Indonesian"],
    },
    LanguageRow {
        code: "ie",
        bibliographic: "ile",
        terminologic: "ile",
        names: &["Interlingue", "Occidental"],
    },
    LanguageRow {
        code: "ig",
        bibliographic: "ibo",
        terminologic: "ibo",
        names: &["Igbo"],
    },
    LanguageRow {
        code: "ii",
        bibliographic: "iii",
        terminologic: "iii",
        names: &["Sichuan Yi", "Nuosu"],
    },
    LanguageRow {
        code: "ik",
        bibliographic: "ipk",
        terminologic: "ipk",
        names: &["Inupiaq"],
    },
    LanguageRow {
        code: "io",
        bibliographic: "ido",
        terminologic: "ido",
        names: &["Ido"],
    },
    LanguageRow {
        code: "is",
        bibliographic: "ice",
        terminologic: "isl",
        names: &["Icelandic"],
    },
    LanguageRow {
        code: "it",
        bibliographic: "ita",
        terminologic: "ita",
        names: &["Italian"],
    },
    LanguageRow {
        code: "iu",
        bibliographic: "iku",
        terminologic: "iku",
        names: &["Inuktitut"],
    },
    LanguageRow {
        code: "ja",
        bibliographic: "jpn",
        terminologic: "jpn",
        names: &["Japanese"],
    },
    LanguageRow {
        code: "jv",
        bibliographic: "jav",
        terminologic: "jav",
        names: &["Javanese"],
    },
    LanguageRow {
        code: "ka",
        bibliographic: "geo",
        terminologic: "kat",
        names: &["Georgian"],
    },
    LanguageRow {
        code: "kg",
        bibliographic: "kon",
        terminologic: "kon",
        names: &["Kongo"],
    },
    LanguageRow {
        code: "ki",
        bibliographic: "kik",
        terminologic: "kik",
        names: &["Kikuyu", "Gikuyu"],
    },
    LanguageRow {
        code: "kj",
        bibliographic: "kua",
        terminologic: "kua",
        names: &["Kuanyama", "Kwanyama"],
    },
    LanguageRow {
        code: "kk",
        bibliographic: "kaz",
        terminologic: "kaz",
        names: &["Kazakh"],
    },
    LanguageRow {
        code: "kl",
        bibliographic: "kal",
        terminologic: "kal",
        names: &["Kalaallisut", "Greenlandic"],
    },
    LanguageRow {
        code: "km",
        bibliographic: "khm",
        terminologic: "khm",
        names: &["Khmer", "Central Khmer"],
    },
    LanguageRow {
        code: "kn",
        bibliographic: "kan",
        terminologic: "kan",
        names: &["Kannada"],
    },
    LanguageRow {
        code: "ko",
        bibliographic: "kor",
        terminologic: "kor",
        names: &["Korean"],
    },
    LanguageRow {
        code: "kr",
        bibliographic: "kau",
        terminologic: "kau",
        names: &["Kanuri"],
    },
    LanguageRow {
        code: "ks",
        bibliographic: "kas",
        terminologic: "kas",
        names: &["Kashmiri"],
    },
    LanguageRow {
        code: "ku",
        bibliographic: "kur",
        terminologic: "kur",
        names: &["Kurdish"],
    },
    LanguageRow {
        code: "kv",
        bibliographic: "kom",
        terminologic: "kom",
        names: &["Komi"],
    },
    LanguageRow {
        code: "kw",
        bibliographic: "cor",
        terminologic: "cor",
        names: &["Cornish"],
    },
    LanguageRow {
        code: "ky",
        bibliographic: "kir",
        terminologic: "kir",
        names: &["Kyrgyz", "Kirghiz"],
    },
    LanguageRow {
        code: "la",
        bibliographic: "lat",
        terminologic: "lat",
        names: &["Latin"],
    },
    LanguageRow {
        code: "lb",
        bibliographic: "ltz",
        terminologic: "ltz",
        names: &["Luxembourgish", "Letzeburgesch"],
    },
    LanguageRow {
        code: "lg",
        bibliographic: "lug",
        terminologic: "lug",
        names: &["Ganda"],
    },
    LanguageRow {
        code: "li",
        bibliographic: "lim",
        terminologic: "lim",
        names: &["Limburgish", "Limburgan", "Limburger"],
    },
    LanguageRow {
        code: "ln",
        bibliographic: "lin",
        terminologic: "lin",
        names: &["Lingala"],
    },
    LanguageRow {
        code: "lo",
        bibliographic: "lao",
        terminologic: "lao",
        names: &["Lao"],
    },
    LanguageRow {
        code: "lt",
        bibliographic: "lit",
        terminologic: "lit",
        names: &["Lithuanian"],
    },
    LanguageRow {
        code: "lu",
        bibliographic: "lub",
        terminologic: "lub",
        names: &["Luba-Katanga"],
    },
    LanguageRow {
        code: "lv",
        bibliographic: "lav",
        terminologic: "lav",
        names: &["Latvian"],
    },
    LanguageRow {
        code: "mg",
        bibliographic: "mlg",
        terminologic: "mlg",
        names: &["Malagasy"],
    },
    LanguageRow {
        code: "mh",
        bibliographic: "mah",
        terminologic: "mah",
        names: &["Marshallese"],
    },
    LanguageRow {
        code: "mi",
        bibliographic: "mao",
        terminologic: "mri",
        names: &["Maori"],
    },
    LanguageRow {
        code: "mk",
        bibliographic: "mac",
        terminologic: "mkd",
        names: &["Macedonian"],
    },
    LanguageRow {
        code: "ml",
        bibliographic: "mal",
        terminologic: "mal",
        names: &["Malayalam"],
    },
    LanguageRow {
        code: "mn",
        bibliographic: "mon",
        terminologic: "mon",
        names: &["Mongolian"],
    },
    LanguageRow {
        code: "mr",
        bibliographic: "mar",
        terminologic: "mar",
        names: &["Marathi"],
    },
    LanguageRow {
        code: "ms",
        bibliographic: "may",
        terminologic: "msa",
        names: &["Malay"],
    },
    LanguageRow {
        code: "mt",
        bibliographic: "mlt",
        terminologic: "mlt",
        names: &["Maltese"],
    },
    LanguageRow {
        code: "my",
        bibliographic: "bur",
        terminologic: "mya",
        names: &["Burmese"],
    },
    LanguageRow {
        code: "na",
        bibliographic: "nau",
        terminologic: "nau",
        names: &["Nauru"],
    },
    LanguageRow {
        code: "nb",
        bibliographic: "nob",
        terminologic: "nob",
        names: &["Norwegian Bokmål"],
    },
    LanguageRow {
        code: "nd",
        bibliographic: "nde",
        terminologic: "nde",
        names: &["North Ndebele"],
    },
    LanguageRow {
        code: "ne",
        bibliographic: "nep",
        terminologic: "nep",
        names: &["Nepali"],
    },
    LanguageRow {
        code: "ng",
        bibliographic: "ndo",
        terminologic: "ndo",
        names: &["Ndonga"],
    },
    LanguageRow {
        code: "nl",
        bibliographic: "dut",
        terminologic: "nld",
        names: &["Dutch"],
    },
    LanguageRow {
        code: "nn",
        bibliographic: "nno",
        terminologic: "nno",
        names: &["Norwegian Nynorsk"],
    },
    LanguageRow {
        code: "no",
        bibliographic: "nor",
        terminologic: "nor",
        names: &["Norwegian"],
    },
    LanguageRow {
        code: "nr",
        bibliographic: "nbl",
        terminologic: "nbl",
        names: &["South Ndebele"],
    },
    LanguageRow {
        code: "nv",
        bibliographic: "nav",
        terminologic: "nav",
        names: &["Navajo", "Navaho"],
    },
    LanguageRow {
        code: "ny",
        bibliographic: "nya",
        terminologic: "nya",
        names: &["Chichewa", "Chewa", "Nyanja"],
    },
    LanguageRow {
        code: "oc",
        bibliographic: "oci",
        terminologic: "oci",
        names: &["Occitan"],
    },
    LanguageRow {
        code: "oj",
        bibliographic: "oji",
        terminologic: "oji",
        names: &["Ojibwa"],
    },
    LanguageRow {
        code: "om",
        bibliographic: "orm",
        terminologic: "orm",
        names: &["Oromo"],
    },
    LanguageRow {
        code: "or",
        bibliographic: "ori",
        terminologic: "ori",
        names: &["Oriya", "Odia"],
    },
    LanguageRow {
        code: "os",
        bibliographic: "oss",
        terminologic: "oss",
        names: &["Ossetian", "Ossetic"],
    },
    LanguageRow {
        code: "pa",
        bibliographic: "pan",
        terminologic: "pan",
        names: &["Punjabi", "Panjabi"],
    },
    LanguageRow {
        code: "pi",
        bibliographic: "pli",
        terminologic: "pli",
        names: &["Pali"],
    },
    LanguageRow {
        code: "pl",
        bibliographic: "pol",
        terminologic: "pol",
        names: &["Polish"],
    },
    LanguageRow {
        code: "ps",
        bibliographic: "pus",
        terminologic: "pus",
        names: &["Pashto", "Pushto"],
    },
    LanguageRow {
        code: "pt",
        bibliographic: "por",
        terminologic: "por",
        names: &["Portuguese"],
    },
    LanguageRow {
        code: "qu",
        bibliographic: "que",
        terminologic: "que",
        names: &["Quechua"],
    },
    LanguageRow {
        code: "rm",
        bibliographic: "roh",
        terminologic: "roh",
        names: &["Romansh"],
    },
    LanguageRow {
        code: "rn",
        bibliographic: "run",
        terminologic: "run",
        names: &["Rundi"],
    },
    LanguageRow {
        code: "ro",
        bibliographic: "rum",
        terminologic: "ron",
        names: &["Romanian"],
    },
    LanguageRow {
        code: "ru",
        bibliographic: "rus",
        terminologic: "rus",
        names: &["Russian"],
    },
    LanguageRow {
        code: "rw",
        bibliographic: "kin",
        terminologic: "kin",
        names: &["Kinyarwanda"],
    },
    LanguageRow {
        code: "sa",
        bibliographic: "san",
        terminologic: "san",
        names: &["Sanskrit"],
    },
    LanguageRow {
        code: "sc",
        bibliographic: "srd",
        terminologic: "srd",
        names: &["Sardinian"],
    },
    LanguageRow {
        code: "sd",
        bibliographic: "snd",
        terminologic: "snd",
        names: &["Sindhi"],
    },
    LanguageRow {
        code: "se",
        bibliographic: "sme",
        terminologic: "sme",
        names: &["Northern Sami"],
    },
    LanguageRow {
        code: "sg",
        bibliographic: "sag",
        terminologic: "sag",
        names: &["Sango"],
    },
    LanguageRow {
        code: "si",
        bibliographic: "sin",
        terminologic: "sin",
        names: &["Sinhala", "Sinhalese"],
    },
    LanguageRow {
        code: "sk",
        bibliographic: "slo",
        terminologic: "slk",
        names: &["Slovak"],
    },
    LanguageRow {
        code: "sl",
        bibliographic: "slv",
        terminologic: "slv",
        names: &["Slovenian"],
    },
    LanguageRow {
        code: "sm",
        bibliographic: "smo",
        terminologic: "smo",
        names: &["Samoan"],
    },
    LanguageRow {
        code: "sn",
        bibliographic: "sna",
        terminologic: "sna",
        names: &["Shona"],
    },
    LanguageRow {
        code: "so",
        bibliographic: "som",
        terminologic: "som",
        names: &["Somali"],
    },
    LanguageRow {
        code: "sq",
        bibliographic: "alb",
        terminologic: "sqi",
        names: &["Albanian"],
    },
    LanguageRow {
        code: "sr",
        bibliographic: "srp",
        terminologic: "srp",
        names: &["Serbian"],
    },
    LanguageRow {
        code: "ss",
        bibliographic: "ssw",
        terminologic: "ssw",
        names: &["Swati"],
    },
    LanguageRow {
        code: "st",
        bibliographic: "sot",
        terminologic: "sot",
        names: &["Southern Sotho"],
    },
    LanguageRow {
        code: "su",
        bibliographic: "sun",
        terminologic: "sun",
        names: &["Sundanese"],
    },
    LanguageRow {
        code: "sv",
        bibliographic: "swe",
        terminologic: "swe",
        names: &["Swedish"],
    },
    LanguageRow {
        code: "sw",
        bibliographic: "swa",
        terminologic: "swa",
        names: &["Swahili"],
    },
    LanguageRow {
        code: "ta",
        bibliographic: "tam",
        terminologic: "tam",
        names: &["Tamil"],
    },
    LanguageRow {
        code: "te",
        bibliographic: "tel",
        terminologic: "tel",
        names: &["Telugu"],
    },
    LanguageRow {
        code: "tg",
        bibliographic: "tgk",
        terminologic: "tgk",
        names: &["Tajik"],
    },
    LanguageRow {
        code: "th",
        bibliographic: "tha",
        terminologic: "tha",
        names: &["Thai"],
    },
    LanguageRow {
        code: "ti",
        bibliographic: "tir",
        terminologic: "tir",
        names: &["Tigrinya"],
    },
    LanguageRow {
        code: "tk",
        bibliographic: "tuk",
        terminologic: "tuk",
        names: &["Turkmen"],
    },
    LanguageRow {
        code: "tl",
        bibliographic: "tgl",
        terminologic: "tgl",
        names: &["Tagalog"],
    },
    LanguageRow {
        code: "tn",
        bibliographic: "tsn",
        terminologic: "tsn",
        names: &["Tswana"],
    },
    LanguageRow {
        code: "to",
        bibliographic: "ton",
        terminologic: "ton",
        names: &["Tongan", "Tonga"],
    },
    LanguageRow {
        code: "tr",
        bibliographic: "tur",
        terminologic: "tur",
        names: &["Turkish"],
    },
    LanguageRow {
        code: "ts",
        bibliographic: "tso",
        terminologic: "tso",
        names: &["Tsonga"],
    },
    LanguageRow {
        code: "tt",
        bibliographic: "tat",
        terminologic: "tat",
        names: &["Tatar"],
    },
    LanguageRow {
        code: "tw",
        bibliographic: "twi",
        terminologic: "twi",
        names: &["Twi"],
    },
    LanguageRow {
        code: "ty",
        bibliographic: "tah",
        terminologic: "tah",
        names: &["Tahitian"],
    },
    LanguageRow {
        code: "ug",
        bibliographic: "uig",
        terminologic: "uig",
        names: &["Uyghur", "Uighur"],
    },
    LanguageRow {
        code: "uk",
        bibliographic: "ukr",
        terminologic: "ukr",
        names: &["Ukrainian"],
    },
    LanguageRow {
        code: "ur",
        bibliographic: "urd",
        terminologic: "urd",
        names: &["Urdu"],
    },
    LanguageRow {
        code: "uz",
        bibliographic: "uzb",
        terminologic: "uzb",
        names: &["Uzbek"],
    },
    LanguageRow {
        code: "ve",
        bibliographic: "ven",
        terminologic: "ven",
        names: &["Venda"],
    },
    LanguageRow {
        code: "vi",
        bibliographic: "vie",
        terminologic: "vie",
        names: &["Vietnamese"],
    },
    LanguageRow {
        code: "vo",
        bibliographic: "vol",
        terminologic: "vol",
        names: &["Volapük"],
    },
    LanguageRow {
        code: "wa",
        bibliographic: "wln",
        terminologic: "wln",
        names: &["Walloon"],
    },
    LanguageRow {
        code: "wo",
        bibliographic: "wol",
        terminologic: "wol",
        names: &["Wolof"],
    },
    LanguageRow {
        code: "xh",
        bibliographic: "xho",
        terminologic: "xho",
        names: &["Xhosa"],
    },
    LanguageRow {
        code: "yi",
        bibliographic: "yid",
        terminologic: "yid",
        names: &["Yiddish"],
    },
    LanguageRow {
        code: "yo",
        bibliographic: "yor",
        terminologic: "yor",
        names: &["Yoruba"],
    },
    LanguageRow {
        code: "za",
        bibliographic: "zha",
        terminologic: "zha",
        names: &["Zhuang", "Chuang"],
    },
    LanguageRow {
        code: "zh",
        bibliographic: "chi",
        terminologic: "zho",
        names: &["Chinese"],
    },
    LanguageRow {
        code: "zu",
        bibliographic: "zul",
        terminologic: "zul",
        names: &["Zulu"],
    },
];

fn language_from_code(token: &str) -> Option<&'static str> {
    let terminologic = LANGUAGES
        .iter()
        .find(|row| token.eq_ignore_ascii_case(row.bibliographic))
        .map_or(token, |row| row.terminologic);
    LANGUAGES.iter().find_map(|row| {
        (token.eq_ignore_ascii_case(row.code)
            || terminologic.eq_ignore_ascii_case(row.terminologic))
        .then_some(row.code)
    })
}

/// Returns whether `token` is an ISO 639-1, ISO 639-2/B or ISO 639-2/T language code in the
/// built-in table.
///
/// The table covers ISO 639-1 languages only. ISO 639-2 codes for languages without an ISO 639-1
/// code, such as `fil` (Filipino) or `haw` (Hawaiian), return `false`.
#[must_use]
pub fn is_language_code(token: &str) -> bool {
    language_from_code(token).is_some()
}

fn language_from_name(token: &str) -> Option<&'static str> {
    LANGUAGES.iter().find_map(|row| {
        row.names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(token))
            .then_some(row.code)
    })
}

/// Maps an ISO 639-1/2 language code or English language name to its BCP 47 primary subtag.
///
/// ISO 639-2/B codes map to their ISO 639-2/T partner and resolve to the same ISO 639-1 code
/// (for example `fre` and `fra` both return `Some("fr")`). The table covers ISO 639-1 languages
/// only, so ISO 639-2-only codes such as `fil` (Filipino) or `haw` (Hawaiian) return `None`.
#[must_use]
pub fn language_from_token(token: &str) -> Option<&'static str> {
    language_from_code(token).or_else(|| language_from_name(token))
}

#[derive(Clone, Copy)]
struct ParsedSuffix {
    language: Option<&'static str>,
    forced: bool,
    hearing_impaired: bool,
}

#[derive(Clone, Copy, Default)]
struct FlagSet {
    forced: bool,
    sdh: bool,
    hi: bool,
}

impl FlagSet {
    fn try_add(&mut self, token: &str) -> bool {
        if token.eq_ignore_ascii_case("forced") {
            if self.forced {
                return false;
            }
            self.forced = true;
            true
        } else if token.eq_ignore_ascii_case("sdh") {
            if self.sdh {
                return false;
            }
            self.sdh = true;
            true
        } else if token.eq_ignore_ascii_case("hi") {
            if self.hi {
                return false;
            }
            self.hi = true;
            true
        } else {
            false
        }
    }

    fn is_only_hi(self) -> bool {
        self.hi && !self.forced && !self.sdh
    }

    fn hearing_impaired(self) -> bool {
        self.sdh || self.hi
    }
}

enum FilmTokens {
    Flags(FlagSet),
    Language(&'static str, FlagSet),
    Invalid,
}

fn parse_film_suffix(suffix: &str) -> Option<ParsedSuffix> {
    let mut state = FilmTokens::Invalid;
    for (index, token) in suffix.split('.').enumerate() {
        if index == 0 {
            let mut flags = FlagSet::default();
            if flags.try_add(token) {
                state = FilmTokens::Flags(flags);
            } else if let Some(language) = language_from_code(token) {
                state = FilmTokens::Language(language, FlagSet::default());
            }
            continue;
        }
        state = match state {
            FilmTokens::Flags(mut flags) => {
                if flags.try_add(token) {
                    FilmTokens::Flags(flags)
                } else {
                    FilmTokens::Invalid
                }
            }
            FilmTokens::Language(language, mut flags) => {
                if flags.try_add(token) {
                    FilmTokens::Language(language, flags)
                } else {
                    FilmTokens::Invalid
                }
            }
            FilmTokens::Invalid => FilmTokens::Invalid,
        };
    }
    match state {
        FilmTokens::Flags(flags) if flags.is_only_hi() => Some(ParsedSuffix {
            language: Some("hi"),
            forced: false,
            hearing_impaired: false,
        }),
        FilmTokens::Flags(flags) => Some(ParsedSuffix {
            language: None,
            forced: flags.forced,
            hearing_impaired: flags.hearing_impaired(),
        }),
        FilmTokens::Language(language, flags) => Some(ParsedSuffix {
            language: Some(language),
            forced: flags.forced,
            hearing_impaired: flags.hearing_impaired(),
        }),
        FilmTokens::Invalid => None,
    }
}

fn parse_subs_suffix(base: &str) -> Option<ParsedSuffix> {
    let mut parts = base.split('.');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(only), None, None, None) => language_from_token(only).map(|language| ParsedSuffix {
            language: Some(language),
            forced: false,
            hearing_impaired: false,
        }),
        (Some(first), Some(code), None, None) if first.eq_ignore_ascii_case("Forced") => {
            language_from_code(code).map(|language| ParsedSuffix {
                language: Some(language),
                forced: true,
                hearing_impaired: false,
            })
        }
        (Some(name), Some(code), None, None) if language_from_name(name).is_some() => {
            language_from_code(code).map(|language| ParsedSuffix {
                language: Some(language),
                forced: false,
                hearing_impaired: false,
            })
        }
        (Some(prefix), Some(code), Some(suffix), None)
            if prefix.eq_ignore_ascii_case("SDH") && suffix.eq_ignore_ascii_case("HI") =>
        {
            language_from_code(code).map(|language| ParsedSuffix {
                language: Some(language),
                forced: false,
                hearing_impaired: true,
            })
        }
        _ => None,
    }
}

fn split_extension(name: &str) -> Option<(&str, &str)> {
    name.rsplit_once('.')
}

fn film_stem(film_name: &str) -> &str {
    split_extension(film_name).map_or(film_name, |(stem, _)| stem)
}

fn fallback_claims_other_video(
    film_stem: &str,
    other_video_stems: &HashSet<&str>,
    base: &str,
) -> bool {
    if other_video_stems.contains(base) {
        return true;
    }
    base.strip_prefix(film_stem)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|suffix| {
            suffix
                .match_indices('.')
                .any(|(index, _)| other_video_stems.contains(&base[..film_stem.len() + 1 + index]))
        })
}

fn checked_track(
    name: String,
    parsed: ParsedSuffix,
    format: SubtitleFormat,
    is_microdvd: &dyn Fn(&str) -> bool,
) -> Option<SidecarTrack> {
    if format == SubtitleFormat::MicroDvd && !is_microdvd(&name) {
        return None;
    }
    Some(SidecarTrack {
        name,
        language: parsed.language.map(str::to_owned),
        forced: parsed.forced,
        hearing_impaired: parsed.hearing_impaired,
        format,
    })
}

fn match_folder_entry(
    film_stem: &str,
    other_video_stems: &HashSet<&str>,
    name: &str,
    is_microdvd: &dyn Fn(&str) -> bool,
) -> Option<SidecarTrack> {
    let (base, extension) = split_extension(name)?;
    let format = SubtitleFormat::from_extension(extension)?;
    let parsed = if base == film_stem {
        None
    } else {
        let suffix = base.strip_prefix(film_stem)?;
        let suffix = suffix.strip_prefix('.')?;
        parse_film_suffix(suffix)
    };
    let parsed = if let Some(parsed) = parsed {
        parsed
    } else {
        if fallback_claims_other_video(film_stem, other_video_stems, base) {
            return None;
        }
        ParsedSuffix {
            language: None,
            forced: false,
            hearing_impaired: false,
        }
    };
    checked_track(name.to_owned(), parsed, format, is_microdvd)
}

fn match_subs_entry(
    folder: &str,
    entry: &str,
    is_microdvd: &dyn Fn(&str) -> bool,
) -> Option<SidecarTrack> {
    let (base, extension) = split_extension(entry)?;
    let format = SubtitleFormat::from_extension(extension)?;
    let parsed = parse_subs_suffix(base)?;
    let name = format!("{folder}/{entry}");
    checked_track(name, parsed, format, is_microdvd)
}

fn sort_key(track: &SidecarTrack) -> (bool, &str, bool, bool, &str) {
    (
        track.language.is_none(),
        track.language.as_deref().unwrap_or_default(),
        track.forced,
        track.hearing_impaired,
        track.name.as_str(),
    )
}

/// Matches subtitle sidecar files for `film_name` from the names in the film folder and `Subs`.
///
/// `film_name` is the film's file name; its final extension is removed to form the stem.
/// `folder_names` holds the names listed in the film's folder. `subs_folder` is the optional
/// `(folder name, entries)` pair for a `Subs` directory; it is used only when the folder name
/// equals `Subs` ignoring ASCII case, and returned names keep the actual folder spelling.
/// `is_microdvd` is called only for `.sub` candidates, with the relative name (`Subs/...` or the
/// film-folder name), and the candidate is kept only when it returns `true`.
///
/// Extensions, flags and language tokens match ignoring ASCII case. Matches are deduplicated by
/// output name and sorted by language (missing language last), then forced, hearing-impaired and
/// name. Matching is pure string work and performs no IO.
#[must_use]
pub fn match_sidecars(
    film_name: &str,
    folder_names: &[&str],
    subs_folder: Option<(&str, &[&str])>,
    is_microdvd: &dyn Fn(&str) -> bool,
) -> Vec<SidecarTrack> {
    let film_stem = film_stem(film_name);
    let other_video_stems: HashSet<&str> = folder_names
        .iter()
        .filter_map(|&name| {
            let (stem, extension) = split_extension(name)?;
            (stem != film_stem
                && VIDEO_EXTENSIONS
                    .iter()
                    .any(|video| extension.eq_ignore_ascii_case(video)))
            .then_some(stem)
        })
        .collect();
    let mut tracks = Vec::new();
    for &name in folder_names {
        if let Some(track) = match_folder_entry(film_stem, &other_video_stems, name, is_microdvd) {
            tracks.push(track);
        }
    }
    if let Some((folder, entries)) = subs_folder
        && folder.eq_ignore_ascii_case("Subs")
    {
        for &entry in entries {
            if let Some(track) = match_subs_entry(folder, entry, is_microdvd) {
                tracks.push(track);
            }
        }
    }
    tracks.sort_by(|left, right| sort_key(left).cmp(&sort_key(right)));
    tracks.dedup_by(|left, right| left.name == right.name);
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;

    fn track(
        name: &str,
        language: Option<&str>,
        forced: bool,
        hearing_impaired: bool,
        format: SubtitleFormat,
    ) -> SidecarTrack {
        SidecarTrack {
            name: name.to_owned(),
            language: language.map(str::to_owned),
            forced,
            hearing_impaired,
            format,
        }
    }

    fn not_microdvd(_: &str) -> bool {
        false
    }

    struct SubRecorder {
        seen: RefCell<Vec<String>>,
        accepted: Option<&'static str>,
    }

    impl SubRecorder {
        fn new(accepted: Option<&'static str>) -> Self {
            Self {
                seen: RefCell::new(Vec::new()),
                accepted,
            }
        }

        fn predicate(&self) -> impl Fn(&str) -> bool + '_ {
            |name| {
                self.seen.borrow_mut().push(name.to_owned());
                self.accepted == Some(name)
            }
        }

        fn seen(&self) -> Vec<String> {
            self.seen.borrow().clone()
        }
    }

    #[test]
    fn matches_video_language_flags_and_extensions() {
        let names = [
            "Movie.mkv",
            "Movie.srt",
            "Movie.en.srt",
            "Movie.fr.forced.srt",
            "Movie.de.sdh.srt",
            "Movie.es.hi.srt",
            "Movie.en.vtt",
            "Movie.ttml",
            "Movie.dfxp",
            "Movie.ass",
            "Movie.ssa",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.de.sdh.srt",
                    Some("de"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.vtt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::WebVtt,
                ),
                track(
                    "Movie.es.hi.srt",
                    Some("es"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.fr.forced.srt",
                    Some("fr"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.ass", None, false, false, SubtitleFormat::Ass,),
                track("Movie.dfxp", None, false, false, SubtitleFormat::Ttml,),
                track("Movie.srt", None, false, false, SubtitleFormat::Srt,),
                track("Movie.ssa", None, false, false, SubtitleFormat::Ssa,),
                track("Movie.ttml", None, false, false, SubtitleFormat::Ttml,),
            ]
        );
    }

    #[test]
    fn matches_subs_folder_patterns_case_insensitively() {
        let entries = [
            "English.en.srt",
            "English.srt",
            "Forced.fr.srt",
            "SDH.de.HI.srt",
            "ja.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &[], Some(("SUBS", &entries)), &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "SUBS/SDH.de.HI.srt",
                    Some("de"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "SUBS/English.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "SUBS/English.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "SUBS/Forced.fr.srt",
                    Some("fr"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("SUBS/ja.srt", Some("ja"), false, false, SubtitleFormat::Srt,),
            ]
        );

        let lower = match_sidecars("Movie.mkv", &[], Some(("subs", &["ja.srt"])), &not_microdvd);
        assert_eq!(
            lower,
            vec![track(
                "subs/ja.srt",
                Some("ja"),
                false,
                false,
                SubtitleFormat::Srt,
            )]
        );

        let ignored = match_sidecars(
            "Movie.mkv",
            &[],
            Some(("Extras", &["English.en.srt"])),
            &not_microdvd,
        );
        assert!(ignored.is_empty());
    }

    #[test]
    fn language_table_maps_names_and_codes_to_bcp47_primary_subtags() {
        let names = [
            "Movie.mkv",
            "Movie.eng.srt",
            "Movie.fre.srt",
            "Movie.ger.srt",
            "Movie.chi.srt",
            "Movie.zho.srt",
            "Movie.the.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.ger.srt",
                    Some("de"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.eng.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.fre.srt",
                    Some("fr"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.chi.srt",
                    Some("zh"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.zho.srt",
                    Some("zh"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.the.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );

        let subs = ["French.fr.srt", "Japanese.ja.srt", "English.srt"];
        let tracks = match_sidecars("Movie.mkv", &[], Some(("Subs", &subs)), &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Subs/English.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Subs/French.fr.srt",
                    Some("fr"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Subs/Japanese.ja.srt",
                    Some("ja"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn language_table_codes_are_unique_and_well_formed() {
        assert_eq!(LANGUAGES.len(), 184);
        let mut codes = HashSet::new();
        let mut bibliographic = HashSet::new();
        let mut terminologic = HashSet::new();
        let mut names = HashSet::new();
        for row in LANGUAGES {
            assert_eq!(row.code.len(), 2);
            assert!(row.code.bytes().all(|byte| byte.is_ascii_lowercase()));
            assert_eq!(row.bibliographic.len(), 3);
            assert!(
                row.bibliographic
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase())
            );
            assert_eq!(row.terminologic.len(), 3);
            assert!(
                row.terminologic
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase())
            );
            assert!(codes.insert(row.code));
            assert!(bibliographic.insert(row.bibliographic));
            assert!(terminologic.insert(row.terminologic));
            assert!(!row.names.is_empty());
            for name in row.names {
                assert!(!name.is_empty());
                assert!(names.insert(name.to_ascii_lowercase()));
                assert_eq!(language_from_token(name), Some(row.code));
            }
            assert_eq!(language_from_token(row.code), Some(row.code));
            assert_eq!(language_from_token(row.bibliographic), Some(row.code));
            assert_eq!(language_from_token(row.terminologic), Some(row.code));
            assert!(is_language_code(row.code));
            assert!(is_language_code(row.bibliographic));
            assert!(is_language_code(row.terminologic));
        }
        assert_eq!(language_from_token("English"), Some("en"));
        assert_eq!(language_from_token("eng"), Some("en"));
        assert_eq!(language_from_token("fre"), Some("fr"));
        assert_eq!(language_from_token("ger"), Some("de"));
        assert_eq!(language_from_token("chi"), Some("zh"));
        assert_eq!(language_from_token("zho"), Some("zh"));
        assert!(!is_language_code("English"));
        assert!(!is_language_code("the"));
        assert_eq!(language_from_token("the"), None);
    }

    #[test]
    fn iso_639_2_bibliographic_codes_map_to_terminologic_subtags() {
        let pairs = [
            ("alb", "sqi", "sq"),
            ("arm", "hye", "hy"),
            ("baq", "eus", "eu"),
            ("bur", "mya", "my"),
            ("chi", "zho", "zh"),
            ("cze", "ces", "cs"),
            ("dut", "nld", "nl"),
            ("fre", "fra", "fr"),
            ("geo", "kat", "ka"),
            ("ger", "deu", "de"),
            ("gre", "ell", "el"),
            ("ice", "isl", "is"),
            ("mac", "mkd", "mk"),
            ("mao", "mri", "mi"),
            ("may", "msa", "ms"),
            ("per", "fas", "fa"),
            ("rum", "ron", "ro"),
            ("slo", "slk", "sk"),
            ("tib", "bod", "bo"),
            ("wel", "cym", "cy"),
        ];
        for (bibliographic, terminologic, primary) in pairs {
            assert_eq!(language_from_token(bibliographic), Some(primary));
            assert_eq!(language_from_token(terminologic), Some(primary));
        }
    }

    #[test]
    fn hi_is_hindi_when_alone_and_hearing_impaired_after_a_language() {
        let names = ["Movie.mkv", "Movie.hi.srt", "Movie.en.hi.srt"];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.en.hi.srt",
                    Some("en"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.hi.srt",
                    Some("hi"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );

        let subs = ["Hindi.hi.srt", "SDH.en.HI.srt"];
        let tracks = match_sidecars("Movie.mkv", &[], Some(("Subs", &subs)), &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Subs/SDH.en.HI.srt",
                    Some("en"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Subs/Hindi.hi.srt",
                    Some("hi"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn flag_only_sidecar_names_keep_their_flags() {
        let names = [
            "Movie.mkv",
            "Movie.forced.srt",
            "Movie.sdh.srt",
            "Movie.forced.sdh.srt",
            "Movie.forced.hi.srt",
            "Movie.hi.forced.srt",
            "Movie.sdh.hi.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track("Movie.sdh.hi.srt", None, false, true, SubtitleFormat::Srt,),
                track("Movie.sdh.srt", None, false, true, SubtitleFormat::Srt,),
                track("Movie.forced.srt", None, true, false, SubtitleFormat::Srt,),
                track("Movie.forced.hi.srt", None, true, true, SubtitleFormat::Srt,),
                track(
                    "Movie.forced.sdh.srt",
                    None,
                    true,
                    true,
                    SubtitleFormat::Srt,
                ),
                track("Movie.hi.forced.srt", None, true, true, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn dotted_film_names_match_their_sidecars() {
        let names = [
            "The.Film.2024.mkv",
            "The.Film.2024.en.forced.srt",
            "The.Film.2024.release.srt",
        ];
        let tracks = match_sidecars("The.Film.2024.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "The.Film.2024.en.forced.srt",
                    Some("en"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "The.Film.2024.release.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn microdvd_sub_is_included_only_when_the_first_line_matches() {
        let recorder = SubRecorder::new(Some("Movie.sub"));
        let names = ["Movie.mkv", "Movie.sub", "Movie.en.sub", "Movie.idx"];
        let tracks = match_sidecars("Movie.mkv", &names, None, &recorder.predicate());
        assert_eq!(
            tracks,
            vec![track(
                "Movie.sub",
                None,
                false,
                false,
                SubtitleFormat::MicroDvd,
            )]
        );
        assert_eq!(recorder.seen(), vec!["Movie.sub", "Movie.en.sub"]);

        let subs_recorder = SubRecorder::new(Some("Subs/English.en.sub"));
        let tracks = match_sidecars(
            "Movie.mkv",
            &[],
            Some(("Subs", &["English.en.sub", "French.fr.sub"])),
            &subs_recorder.predicate(),
        );
        assert_eq!(
            tracks,
            vec![track(
                "Subs/English.en.sub",
                Some("en"),
                false,
                false,
                SubtitleFormat::MicroDvd,
            )]
        );
        assert_eq!(
            subs_recorder.seen(),
            vec!["Subs/English.en.sub", "Subs/French.fr.sub"]
        );
    }

    #[test]
    fn unmatched_same_stem_subtitle_is_offered_without_language() {
        let names = [
            "Movie.mkv",
            "Movie.release.srt",
            "Movie.extra.dfxp",
            "Movie2.srt",
            "Other.srt",
            "Movie.txt",
            "Movie",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track("Movie.extra.dfxp", None, false, false, SubtitleFormat::Ttml,),
                track("Movie.release.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn fallback_does_not_claim_another_video_stem() {
        let names = [
            "Movie.mkv",
            "Movie.Part2.txt",
            "Movie.Part2.mkv",
            "Movie.Part2.srt",
            "Movie.Part2.en.srt",
            "Movie.Part2.extra.en.srt",
            "Movie.extra.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![track(
                "Movie.extra.srt",
                None,
                false,
                false,
                SubtitleFormat::Srt,
            )]
        );
    }

    #[test]
    fn shorter_other_video_stem_does_not_block_longer_film_fallbacks() {
        let names = [
            "Movie.mkv",
            "Movie.Part2.mkv",
            "Movie.Part2.extra.en.srt",
            "Movie.Part2.extra.srt",
            "Movie.Part2.en.srt",
        ];
        let tracks = match_sidecars("Movie.Part2.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.Part2.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.Part2.extra.en.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.Part2.extra.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn multiple_flags_after_a_language_are_parsed_in_any_order() {
        let names = [
            "Movie.mkv",
            "Movie.en.sdh.forced.srt",
            "Movie.en.forced.hi.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.en.forced.hi.srt",
                    Some("en"),
                    true,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.sdh.forced.srt",
                    Some("en"),
                    true,
                    true,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn duplicate_names_are_listed_once() {
        let names = [
            "Movie.mkv",
            "Movie.en.srt",
            "Movie.en.srt",
            "Movie.srt",
            "Movie.srt",
        ];
        let subs = ["English.en.srt", "English.en.srt", "ja.srt", "ja.srt"];
        let tracks = match_sidecars("Movie.mkv", &names, Some(("Subs", &subs)), &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Subs/English.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Subs/ja.srt", Some("ja"), false, false, SubtitleFormat::Srt,),
                track("Movie.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn results_sort_by_language_forced_sdh_name() {
        let names = [
            "Movie.mkv",
            "Movie.fr.srt",
            "Movie.fr.forced.srt",
            "Movie.en.sdh.srt",
            "Movie.en.srt",
            "Movie.en.forced.srt",
            "Movie.en.vtt",
            "Movie.de.srt",
            "Movie.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.de.srt",
                    Some("de"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.vtt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::WebVtt,
                ),
                track(
                    "Movie.en.sdh.srt",
                    Some("en"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.forced.srt",
                    Some("en"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.fr.srt",
                    Some("fr"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.fr.forced.srt",
                    Some("fr"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn a_folder_without_subs_still_matches_film_folder_files() {
        let tracks = match_sidecars(
            "Movie.mkv",
            &["Movie.mkv", "Movie.en.srt"],
            None,
            &not_microdvd,
        );
        assert_eq!(
            tracks,
            vec![track(
                "Movie.en.srt",
                Some("en"),
                false,
                false,
                SubtitleFormat::Srt,
            )]
        );
        assert!(match_sidecars("Movie.mkv", &[], None, &not_microdvd).is_empty());
    }

    #[test]
    fn from_extension_recognises_formats_case_insensitively() {
        assert_eq!(
            SubtitleFormat::from_extension("srt"),
            Some(SubtitleFormat::Srt)
        );
        assert_eq!(
            SubtitleFormat::from_extension("SRT"),
            Some(SubtitleFormat::Srt)
        );
        assert_eq!(
            SubtitleFormat::from_extension(".srt"),
            Some(SubtitleFormat::Srt)
        );
        assert_eq!(
            SubtitleFormat::from_extension("ass"),
            Some(SubtitleFormat::Ass)
        );
        assert_eq!(
            SubtitleFormat::from_extension("ssa"),
            Some(SubtitleFormat::Ssa)
        );
        assert_eq!(
            SubtitleFormat::from_extension("vtt"),
            Some(SubtitleFormat::WebVtt)
        );
        assert_eq!(
            SubtitleFormat::from_extension("ttml"),
            Some(SubtitleFormat::Ttml)
        );
        assert_eq!(
            SubtitleFormat::from_extension("dfxp"),
            Some(SubtitleFormat::Ttml)
        );
        assert_eq!(
            SubtitleFormat::from_extension("DFXP"),
            Some(SubtitleFormat::Ttml)
        );
        assert_eq!(
            SubtitleFormat::from_extension("sub"),
            Some(SubtitleFormat::MicroDvd)
        );
        assert_eq!(SubtitleFormat::from_extension("idx"), None);
        assert_eq!(SubtitleFormat::from_extension(".idx"), None);
        assert_eq!(SubtitleFormat::from_extension("txt"), None);
        assert_eq!(SubtitleFormat::from_extension(""), None);
    }

    #[test]
    fn extensions_flags_and_language_tokens_are_case_insensitive() {
        let names = [
            "Movie.mkv",
            "Movie.EN.FORCED.SRT",
            "Movie.de.SDH.VTT",
            "Movie.HI.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.de.SDH.VTT",
                    Some("de"),
                    false,
                    true,
                    SubtitleFormat::WebVtt,
                ),
                track(
                    "Movie.EN.FORCED.SRT",
                    Some("en"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.HI.srt",
                    Some("hi"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );

        let subs = ["FORCED.FR.SRT", "sdh.de.hi.srt", "english.srt"];
        let tracks = match_sidecars("Movie.mkv", &[], Some(("sUbS", &subs)), &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "sUbS/sdh.de.hi.srt",
                    Some("de"),
                    false,
                    true,
                    SubtitleFormat::Srt,
                ),
                track(
                    "sUbS/english.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "sUbS/FORCED.FR.SRT",
                    Some("fr"),
                    true,
                    false,
                    SubtitleFormat::Srt,
                ),
            ]
        );
    }

    #[test]
    fn duplicate_or_unknown_flags_fall_back_without_language() {
        let names = [
            "Movie.mkv",
            "Movie.en.forced.forced.srt",
            "Movie.en.sdh.sdh.srt",
            "Movie.en.unknown.srt",
            "Movie.hi.hi.srt",
            "Movie.release.extra.srt",
            "Movie.sdh.sdh.srt",
        ];
        let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.en.forced.forced.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.sdh.sdh.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track(
                    "Movie.en.unknown.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.hi.hi.srt", None, false, false, SubtitleFormat::Srt,),
                track(
                    "Movie.release.extra.srt",
                    None,
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.sdh.sdh.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn every_video_extension_blocks_its_other_stem_fallback() {
        assert_eq!(
            VIDEO_EXTENSIONS,
            &[
                "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mpg", "mpeg", "wmv",
                "flv", "ogv", "3gp"
            ]
        );
        for &extension in VIDEO_EXTENSIONS {
            for variant in [extension.to_owned(), extension.to_ascii_uppercase()] {
                let other_video = format!("Movie.Part2.{variant}");
                let names = ["Movie.mkv", other_video.as_str(), "Movie.Part2.srt"];
                let tracks = match_sidecars("Movie.mkv", &names, None, &not_microdvd);
                assert!(
                    tracks.is_empty(),
                    "expected {other_video} to block the fallback"
                );
            }
        }
    }

    #[test]
    fn film_name_without_an_extension_uses_the_whole_name_as_stem() {
        let tracks = match_sidecars("Movie", &["Movie.en.srt", "Movie.srt"], None, &not_microdvd);
        assert_eq!(
            tracks,
            vec![
                track(
                    "Movie.en.srt",
                    Some("en"),
                    false,
                    false,
                    SubtitleFormat::Srt,
                ),
                track("Movie.srt", None, false, false, SubtitleFormat::Srt,),
            ]
        );
    }

    #[test]
    fn subs_names_that_do_not_match_a_pattern_are_ignored() {
        let entries = [
            "Bogus.srt",
            "English.xx.srt",
            "Forced.srt",
            "Forced.xx.srt",
            "SDH.en.srt",
            "SDH.en.XX.srt",
            "SDH.xx.HI.srt",
            "SDH.en.HI.extra.srt",
            "English.en.forced.srt",
            "English.en.sub",
            "en.fr.srt",
            "English.txt",
            "English",
            "Movie.srt",
            "",
        ];
        let tracks = match_sidecars("Movie.mkv", &[], Some(("Subs", &entries)), &not_microdvd);
        assert!(tracks.is_empty());
    }

    #[test]
    fn microdvd_predicate_is_only_called_for_sub_candidates() {
        let recorder = SubRecorder::new(None);
        let tracks = match_sidecars(
            "Movie.mkv",
            &["Movie.en.srt", "Movie.sub", "Other.sub"],
            None,
            &recorder.predicate(),
        );
        assert_eq!(
            tracks,
            vec![track(
                "Movie.en.srt",
                Some("en"),
                false,
                false,
                SubtitleFormat::Srt,
            )]
        );
        assert_eq!(recorder.seen(), vec!["Movie.sub"]);
    }
}
