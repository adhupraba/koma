//! The file name parser: what a file's path says about the film or episode in it. Pure text work, no IO
//! (docs/superpowers/specs/2026-12-24-file-name-parser-design.md).

mod read;
mod tags;
#[cfg(test)]
mod tests;
mod token;

use read::{Name, Place};

/// The most bytes of one file or folder name that are read; the rest is ignored.
pub const MAX_NAME_BYTES: usize = 1024;

/// How many folders above the file are read, nearest first.
const MAX_FOLDERS: usize = 4;

/// The names of folders that hold bonus files, compared with [`same_title`].
const EXTRA_FOLDERS: &[&str] = &[
    "extras",
    "featurettes",
    "trailers",
    "sample",
    "samples",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "bonus",
];

/// What a file's path says about it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedName {
    /// The title of the film or show. Empty only when the path names nothing.
    pub title: String,
    /// The year of the film, or the one a show is told apart by.
    pub year: Option<u16>,
    /// The episodes in the file; `None` for anything that is not an episode.
    pub episodes: Option<Episodes>,
    /// The title of the episode.
    pub episode_title: Option<String>,
    /// Which part of a film split over several files this is, from 1.
    pub part: Option<u8>,
    /// Whether this is a sample, a trailer or another bonus file.
    pub extra: bool,
    /// What the name says about the release.
    pub tags: Tags,
    /// The checksum of the file that the name carries, as in `[1A2B3C4D]`.
    pub crc: Option<u32>,
}

/// The episodes in one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Episodes {
    /// The season, 0 for specials; `None` when the episodes are counted through all seasons.
    pub season: Option<u16>,
    /// The first episode.
    pub first: u16,
    /// The last episode, the same as `first` in a file with one.
    pub last: u16,
}

/// What a name says about the release. Probing the file gives the real values.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    /// The height of the picture: 1080 for `1080p`.
    pub resolution: Option<u16>,
    /// Where the release was made from.
    pub source: Option<Source>,
    /// The video codec.
    pub video: Option<VideoCodec>,
    /// Bits per colour component.
    pub bit_depth: Option<u8>,
    /// The first audio codec named.
    pub audio: Option<AudioCodec>,
    /// The version of the film.
    pub edition: Option<Edition>,
    /// Who made the release.
    pub group: Option<String>,
}

/// Where a release was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A Blu-ray disc.
    BluRay,
    /// A stream saved as it was sent (`WEB-DL`, `WEB`).
    Web,
    /// A stream encoded again (`WEBRip`).
    WebRip,
    /// A television broadcast.
    Tv,
    /// A DVD.
    Dvd,
}

/// A video codec named in a file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    /// H.264, also called AVC.
    H264,
    /// H.265, also called HEVC.
    Hevc,
    /// AV1.
    Av1,
    /// VP9.
    Vp9,
    /// VC-1.
    Vc1,
    /// MPEG-2.
    Mpeg2,
    /// MPEG-4 Part 2, as `XviD` and `DivX` make it.
    Mpeg4,
}

/// An audio codec named in a file name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCodec {
    /// AAC.
    Aac,
    /// Dolby Digital (AC-3).
    Ac3,
    /// Dolby Digital Plus (E-AC-3).
    Eac3,
    /// Dolby `TrueHD`.
    TrueHd,
    /// DTS.
    Dts,
    /// DTS-HD, high resolution or master audio, and DTS:X.
    DtsHd,
    /// FLAC.
    Flac,
    /// Opus.
    Opus,
    /// MP3.
    Mp3,
    /// Uncompressed sound.
    Pcm,
}

/// A version of a film.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    /// Longer than the version shown in cinemas.
    Extended,
    /// The director's cut.
    DirectorsCut,
    /// The version shown in cinemas.
    Theatrical,
    /// The final cut.
    FinalCut,
    /// Without cuts.
    Uncut,
    /// Not submitted for an age rating.
    Unrated,
    /// Restored from the original material.
    Remastered,
    /// In the picture shape of IMAX cinemas.
    Imax,
    /// A special edition.
    Special,
    /// An ultimate edition.
    Ultimate,
}

impl Tags {
    /// Takes what is missing from `other`.
    fn fill(&mut self, other: &Self) {
        self.resolution = self.resolution.or(other.resolution);
        self.source = self.source.or(other.source);
        self.video = self.video.or(other.video);
        self.bit_depth = self.bit_depth.or(other.bit_depth);
        self.audio = self.audio.or(other.audio);
        self.edition = self.edition.or(other.edition);
        if self.group.is_none() {
            self.group.clone_from(&other.group);
        }
    }
}

/// Reads `path`, a file's path inside its source with `/` between folders and with the file's extension.
///
/// ```
/// let film = koma_library::name::parse("Glass.Harbour.1994.1080p.BluRay.x264-GROUP.mkv");
/// assert_eq!(film.title, "Glass Harbour");
/// assert_eq!(film.year, Some(1994));
/// assert_eq!(film.tags.resolution, Some(1080));
/// ```
#[must_use]
pub fn parse(path: &str) -> ParsedName {
    let (folders, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = match file.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => file,
    };
    let (stem, file) = (read::limited(stem), read::limited(file));
    let folders: Vec<&str> = folders
        .rsplit('/')
        .filter(|folder| !folder.is_empty())
        .take(MAX_FOLDERS)
        .map(read::limited)
        .collect();
    let in_extras = folders
        .first()
        .is_some_and(|parent| EXTRA_FOLDERS.iter().any(|name| same_title(name, parent)));
    let folders: Vec<Name> = folders
        .into_iter()
        .map(|folder| read::read(folder, Place::Folder))
        .collect();
    // "Season 1/Disc 1/01 - Dusk" lies in a season too.
    let nearest = folders.iter().find(|folder| !folder.is_part());
    let titled = folders
        .iter()
        .find(|folder| !folder.parsed.title.is_empty());
    let place = if nearest.is_some_and(|folder| folder.season.is_some()) {
        let show = titled.map_or("", |folder| &folder.parsed.title);
        Place::SeasonFile { show }
    } else {
        let clear = titled.filter(|folder| folder.is_clear());
        Place::File {
            film: clear.map(|folder| folder.parsed.title.as_str()),
        }
    };
    let mut parsed = read::read(stem, place).parsed;
    parsed.extra |= in_extras;
    if !parsed.extra {
        add_folders(&mut parsed, &folders);
    }
    if parsed.title.is_empty() {
        parsed.title = read::clean(stem);
    }
    if parsed.title.is_empty() {
        file.clone_into(&mut parsed.title);
    }
    parsed
}

/// Completes what the file's own name says with its folders, nearest first.
fn add_folders(file: &mut ParsedName, folders: &[Name]) {
    let parent = folders.first().map(|parent| &parent.parsed);
    // "Glass.Harbour.S01E03-GROUP/gh.s01e03": the folder of a single episode has the better title.
    if let Some(parent) = parent.filter(|parent| {
        file.episodes.is_some() && parent.episodes == file.episodes && !parent.title.is_empty()
    }) {
        file.title.clone_from(&parent.title);
        if file.episode_title.is_none() {
            file.episode_title.clone_from(&parent.episode_title);
        }
    }
    // A longer title is more likely another film, or a bonus file, than a short form of the folder's.
    let short = !file.title.contains(' ');
    if file.year.is_none() && file.episodes.is_none() && short {
        // Above the folder of a season stands the show, not a film.
        let named = folders
            .iter()
            .take_while(|folder| folder.season.is_none() || folder.parsed.episodes.is_some())
            .find(|folder| !folder.parsed.title.is_empty() || folder.parsed.episodes.is_some());
        if let Some(folder) = named.filter(|folder| folder.is_clear()) {
            file.title.clone_from(&folder.parsed.title);
            file.year = folder.parsed.year;
            file.episodes = folder.parsed.episodes;
            file.episode_title.clone_from(&folder.parsed.episode_title);
        }
    }
    if file.title.is_empty() {
        file.title = folders
            .iter()
            .map(|folder| &folder.parsed.title)
            .find(|title| !title.is_empty())
            .cloned()
            .unwrap_or_default();
    }
    if let Some(episodes) = &mut file.episodes {
        let season = || folders.iter().find_map(|folder| folder.season);
        episodes.season = episodes.season.or_else(season);
    }
    // The disc of a season is no part of its episodes.
    if file.episodes.is_none() {
        file.part = file.part.or(parent.and_then(|parent| parent.part));
    }
    for folder in folders {
        let same = same_title(&folder.parsed.title, &file.title);
        if same {
            file.year = file.year.or(folder.parsed.year);
        }
        if same || folder.parsed.title.is_empty() {
            file.tags.fill(&folder.parsed.tags);
        }
    }
}

/// Whether a folder name only identifies a part of a film, such as `CD1` or `Disc 2`.
pub(crate) fn is_part_folder(name: &str) -> bool {
    read::read(read::limited(name), Place::Folder).is_part()
}

/// Whether `name` is the folder of a season below the folder of its show, `above`: it says which season is in it, such
/// as `Season 2`, and no title stands before that but the one of the folder above.
pub(crate) fn is_season_folder(name: &str, above: Option<&str>) -> bool {
    let folder = |name| read::read(read::limited(name), Place::Folder);
    let read = folder(name);
    let title = &read.parsed.title;
    read.season.is_some()
        && (title.is_empty()
            || above.is_some_and(|above| same_title(&folder(above).parsed.title, title)))
}

/// Whether two titles have the same letters and digits, in any case.
fn same_title(a: &str, b: &str) -> bool {
    let plain = |title: &str| -> String {
        title
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    plain(a) == plain(b)
}
