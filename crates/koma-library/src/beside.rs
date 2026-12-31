//! What lies beside the files of an item: an NFO file and pictures (step 11 design §5, ADR-0071).

#[cfg(test)]
pub(crate) mod tests;

use koma_core::{
    DetailsItem, Entry, EntryKind, Interrupt, JobStore, MatchItemKind, RandomAccess, SourceError,
    SourceId, StoreError, VPath,
};

use crate::jobs::SourceLookup;
use crate::local::{LocalArtworkRole, classify_local_artwork};
use crate::name::{is_part_folder, is_season_folder};

/// The largest NFO file that is read.
pub(crate) const MAX_NFO_BYTES: usize = 1024 * 1024;

/// The files beside an item that say something about it. No `Debug`, because a path prints (ADR-0028).
#[derive(Default)]
pub(crate) struct Beside {
    pub(crate) nfo: Option<VPath>,
    pub(crate) poster: Option<VPath>,
    pub(crate) backdrop: Option<VPath>,
    pub(crate) logo: Option<VPath>,
}

/// Why nothing could be looked at.
#[derive(Debug)]
pub(crate) enum LookError {
    /// Every folder of the item is away: its source is not there.
    Away,
    /// The metadata provider could not be asked.
    ProviderAway,
    /// The work was stopped.
    Interrupted,
    /// The library could not be read.
    Store(StoreError),
}

impl From<StoreError> for LookError {
    fn from(error: StoreError) -> LookError {
        LookError::Store(error)
    }
}

/// A folder that files of an item lie in, or one above their part and season folders.
struct Folder<'a> {
    source: SourceId,
    /// `None` for the root of the source.
    path: Option<&'a str>,
    /// For each of the files the name in this folder that leads to it.
    next: Vec<&'a str>,
    /// The names without their ending of the videos that this is the folder of.
    videos: Vec<&'a str>,
}

/// Which folders to step above when looking for files shared by an item.
#[derive(Clone, Copy)]
pub(crate) enum ClimbKind {
    None,
    Film,
    Show,
}

/// The folder of a path, `None` for the root, and the name in it.
pub(crate) fn split(path: &str) -> (Option<&str>, &str) {
    path.rsplit_once('/')
        .map_or((None, path), |(folder, name)| (Some(folder), name))
}

/// Steps above part folders (for films) or season and part folders (for shows), returning the resulting folder and
/// the child entry leading toward the original file.
pub(crate) fn climb_folder<'a>(
    mut path: Option<&'a str>,
    mut next: &'a str,
    kind: ClimbKind,
) -> (Option<&'a str>, &'a str) {
    // The folder of a disc or of a season is not where the files of a film or show are put.
    let climbs: fn(&str, Option<&str>) -> bool = match kind {
        ClimbKind::None => return (path, next),
        ClimbKind::Film => |name, _| is_part_folder(name),
        ClimbKind::Show => |name, above| is_season_folder(name, above) || is_part_folder(name),
    };
    let season_or_disc =
        |&(above, name): &(Option<&str>, &str)| climbs(name, above.map(|above| split(above).1));
    while let Some((above, name)) = path.map(split).filter(season_or_disc) {
        (path, next) = (above, name);
    }
    (path, next)
}

/// The folders to look into, each once, in the order of the files.
fn folders(item: &DetailsItem) -> Vec<Folder<'_>> {
    let climb = match item.kind {
        MatchItemKind::Film => ClimbKind::Film,
        MatchItemKind::Show => ClimbKind::Show,
        MatchItemKind::Episode { .. } | MatchItemKind::Other => ClimbKind::None,
    };
    let mut folders: Vec<Folder<'_>> = Vec::new();
    for file in &item.files {
        let (path, video) = split(file.path());
        let (path, next) = climb_folder(path, video, climb);
        let video = video.rsplit_once('.').map_or(video, |(stem, _)| stem);
        let source = file.source();
        let known = folders
            .iter_mut()
            .find(|folder| folder.source == source && folder.path == path);
        if let Some(folder) = known {
            folder.next.push(next);
            folder.videos.push(video);
        } else {
            folders.push(Folder {
                source,
                path,
                next: vec![next],
                videos: vec![video],
            });
        }
    }
    folders
}

/// What is in `folder`, or `None` when it is away: its source is not there or does not answer, or the folder is not there
/// or lacks what leads to the item's files, as an empty mount point does. A folder that cannot be read for another reason
/// is there and has nothing.
fn list(
    source: SourceLookup<'_, '_>,
    folder: &Folder<'_>,
) -> Result<Option<Vec<Entry>>, LookError> {
    let Some(media) = source(folder.source) else {
        return Ok(None);
    };
    // A path of folders above a file is a path.
    let path = folder
        .path
        .and_then(|path| VPath::new(folder.source, path).ok());
    match media.list_with_stat(path.as_ref()) {
        Ok(entries) => {
            let leads = |(entry, _): &(Entry, _)| folder.next.contains(&entry.name.as_str());
            let there = entries.iter().any(leads);
            Ok(there.then(|| entries.into_iter().map(|(entry, _)| entry).collect()))
        }
        Err(SourceError::Interrupted) => Err(LookError::Interrupted),
        Err(SourceError::Unavailable | SourceError::TimedOut | SourceError::NotFound) => Ok(None),
        Err(_) => Ok(Some(Vec::new())),
    }
}

/// What a file beside a video can be.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Nfo,
    Poster,
    Backdrop,
    Logo,
    Thumb,
}

impl Role {
    fn of_picture(role: LocalArtworkRole) -> Option<Role> {
        match role {
            LocalArtworkRole::Poster => Some(Role::Poster),
            LocalArtworkRole::Backdrop => Some(Role::Backdrop),
            LocalArtworkRole::ClearLogo => Some(Role::Logo),
            LocalArtworkRole::Thumb => Some(Role::Thumb),
            LocalArtworkRole::ClearArt | LocalArtworkRole::SeasonPoster(_) => None,
        }
    }
}

/// The role of the file `name` for an item of `kind`, and whether it is one of the names without a video, which say
/// something about the whole folder. Only a film and a show take those.
fn role_of(kind: MatchItemKind, name: &str, videos: &[&str]) -> Option<(Role, bool)> {
    let folder_names = matches!(kind, MatchItemKind::Film | MatchItemKind::Show);
    let video_names = kind != MatchItemKind::Show;
    if let Some((stem, ending)) = name.rsplit_once('.')
        && ending.eq_ignore_ascii_case("nfo")
    {
        if video_names && videos.iter().any(|video| video.eq_ignore_ascii_case(stem)) {
            return Some((Role::Nfo, false));
        }
        let whole = match kind {
            MatchItemKind::Film => "movie",
            MatchItemKind::Show => "tvshow",
            MatchItemKind::Episode { .. } | MatchItemKind::Other => return None,
        };
        return stem
            .eq_ignore_ascii_case(whole)
            .then_some((Role::Nfo, true));
    }
    if let Some(role) = classify_local_artwork(name, None) {
        return Role::of_picture(role)
            .filter(|_| folder_names)
            .map(|role| (role, true));
    }
    let role = videos
        .iter()
        .filter(|_| video_names)
        .find_map(|video| classify_local_artwork(name, Some(video)))?;
    Role::of_picture(role).map(|role| (role, false))
}

/// Looks for the NFO file and the pictures of `item` in the folders of its files. Of each kind the first folder that has
/// one wins, and in a folder a name with the video before one without, then the alphabet. A thumbnail is the backdrop
/// when there is no other.
///
/// # Errors
/// [`LookError::Away`] when every folder is away, [`LookError::Interrupted`] and [`LookError::Store`].
pub(crate) fn look(
    store: &dyn JobStore,
    source: SourceLookup<'_, '_>,
    item: &DetailsItem,
) -> Result<Beside, LookError> {
    let folders = folders(item);
    let mut listed = Vec::new();
    for folder in &folders {
        if let Some(entries) = list(source, folder)? {
            listed.push((folder, entries));
        }
    }
    if listed.is_empty() && !folders.is_empty() {
        return Err(LookError::Away);
    }
    let mut found = Beside::default();
    let mut thumb = None;
    for (folder, entries) in listed {
        let mut files: Vec<(Role, bool, &str)> = entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::File)
            .filter_map(|entry| {
                let (role, whole) = role_of(item.kind, &entry.name, &folder.videos)?;
                Some((role, whole, entry.name.as_str()))
            })
            .collect();
        // Asked only when it matters.
        if files.iter().any(|file| file.1) {
            let path = folder
                .path
                .and_then(|path| VPath::new(folder.source, path).ok());
            let shared =
                |by_shows| store.folder_is_shared(item.id, folder.source, path.as_ref(), by_shows);
            if shared(false)? {
                // Only another show makes `tvshow.nfo` unclear.
                let nfo_stays = item.kind == MatchItemKind::Show && !shared(true)?;
                files.retain(|file| !file.1 || nfo_stays && file.0 == Role::Nfo);
            }
        }
        files.sort_by_key(|&(_, whole, name)| (whole, name));
        let first = |wanted: Role| {
            let (_, _, name) = files.iter().find(|file| file.0 == wanted)?;
            let path = folder
                .path
                .map_or_else(|| (*name).to_owned(), |path| format!("{path}/{name}"));
            VPath::new(folder.source, path).ok()
        };
        found.nfo = found.nfo.or_else(|| first(Role::Nfo));
        found.poster = found.poster.or_else(|| first(Role::Poster));
        found.backdrop = found.backdrop.or_else(|| first(Role::Backdrop));
        found.logo = found.logo.or_else(|| first(Role::Logo));
        thumb = thumb.or_else(|| first(Role::Thumb));
    }
    found.backdrop = found.backdrop.or(thumb);
    Ok(found)
}

/// The content of `path`, or `None` when it is larger than `limit` or cannot be read.
///
/// # Errors
/// [`LookError::Away`] when its source is not there or does not answer, and [`LookError::Interrupted`].
pub(crate) fn read_small(
    source: SourceLookup<'_, '_>,
    path: &VPath,
    limit: usize,
    interrupt: &Interrupt,
) -> Result<Option<Vec<u8>>, LookError> {
    let Some(media) = source(path.source()) else {
        return Err(LookError::Away);
    };
    let read = media
        .open(path, interrupt.clone())
        .and_then(|mut stream| read_up_to(&mut *stream, limit));
    match read {
        Ok(data) => Ok(data),
        Err(SourceError::Interrupted) => Err(LookError::Interrupted),
        Err(SourceError::Unavailable | SourceError::TimedOut) => Err(LookError::Away),
        Err(_) => Ok(None),
    }
}

/// Reads all of `stream` if it has at most `limit` bytes. A size that is known can be wrong or missing, so the bytes are
/// counted too.
fn read_up_to(stream: &mut dyn RandomAccess, limit: usize) -> Result<Option<Vec<u8>>, SourceError> {
    if stream.size().is_some_and(|size| size > limit as u64) {
        return Ok(None);
    }
    let mut data = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let read = stream.read_at(data.len() as u64, &mut chunk)?;
        if read == 0 {
            return Ok(Some(data));
        }
        data.extend_from_slice(&chunk[..read]);
        if data.len() > limit {
            return Ok(None);
        }
    }
}
