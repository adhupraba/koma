//! What the selected track gives `libass`. Of a track in the film's files, its packets: ASS packets as they are, except
//! that those of later parts get a new `ReadOrder` (`part_order`), and the lines that `FFmpeg` decodes from text,
//! numbered anew. Of a sidecar, the whole file as one script.

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use koma_core::{
    Interrupt, MediaTime, Playable, PlaybackError, SourceError, TextStyle, TrackId, TrackSource,
    VPath,
};
use koma_ffmpeg::{FfmpegError, SubtitleDecoder, SubtitleRect};
use koma_subs::ass_writer::{self, play_res, stream_header};
use koma_subs::sidecar::SubtitleFormat;
use koma_subs::text::{MAX_TEXT_BYTES, decode};
use koma_subs::{FfiError, Session, microdvd, srt, ttml, webvtt};

use super::SubtitleSource;
use super::store::{StoredPacket, SubtitleStore};
use crate::demux::Opener;

/// How many bytes of a sidecar are read at a time.
const SIDECAR_PART: usize = 65_536;

/// How long a line shows when neither the decoder nor the file says.
const DEFAULT_DURATION: MediaTime = MediaTime::from_nanos(5_000_000_000);

/// How the tracks of a film are decoded, as far as taken from the store: by track and segment.
#[derive(Default)]
pub(crate) struct Sources(HashMap<(TrackId, usize), SubtitleSource>);

impl Sources {
    /// The source of `track` in `segment`, taken from the store the first time it is there.
    pub(crate) fn get(
        &mut self,
        store: &SubtitleStore,
        track: TrackId,
        segment: usize,
    ) -> Option<&mut SubtitleSource> {
        match self.0.entry((track, segment)) {
            Entry::Occupied(entry) => Some(entry.into_mut()),
            Entry::Vacant(entry) => store
                .take_source(track, segment)
                .map(|source| entry.insert(source)),
        }
    }

    /// Whether `track` is decoded from text in some part.
    pub(crate) fn has_text(&self, track: TrackId) -> bool {
        self.0
            .iter()
            .any(|((of, _), source)| *of == track && matches!(source, SubtitleSource::Text(_)))
    }

    /// Lets the text decoders of `track` start afresh.
    ///
    /// # Errors
    /// What [`SubtitleDecoder::flush`] gives.
    pub(crate) fn flush(&mut self, track: TrackId) -> Result<(), FfmpegError> {
        let mut of_track = self.0.iter_mut().filter(|((of, _), _)| *of == track);
        of_track.try_for_each(|(_, source)| match source {
            SubtitleSource::Text(decoder) => decoder.flush(),
            _ => Ok(()),
        })
    }
}

/// The `ReadOrder`s that each part of a film has for itself in ASS.
const PART_ORDERS: u64 = 1 << 20;

/// What a line read again has in common with itself: its segment, time in the file, duration and hash. The data is
/// known by its hash only, so two lines of one time and duration whose hashes collide are taken for one.
type Identity = (usize, i64, Option<MediaTime>, u64);

/// What the track in `libass` was given since it was loaded.
#[derive(Default)]
pub(crate) struct Fed {
    /// The number of the last packet taken from the store.
    after: u64,
    /// The start in the store of every line that was fed.
    lines: HashMap<Identity, MediaTime>,
    /// Whether the track has its header.
    headed: bool,
    /// The `ReadOrder` of the next decoded line.
    order: u64,
}

/// What the packets that arrived did.
#[derive(Default)]
pub(crate) struct Arrived {
    /// A line that was fed is now at another start, so the track holds a wrong one.
    pub(crate) stale: bool,
    /// The earliest start of the lines that were fed.
    pub(crate) earliest: Option<MediaTime>,
}

/// Where the lines come from and go to.
pub(crate) struct Feeding<'a> {
    pub(crate) track: TrackId,
    pub(crate) store: &'a SubtitleStore,
    pub(crate) sources: &'a mut Sources,
    pub(crate) session: &'a mut Session,
    /// The style of decoded text.
    pub(crate) style: TextStyle,
}

impl Fed {
    /// Feeds what has arrived since the last call. No lock of the store is held meanwhile.
    ///
    /// # Errors
    /// [`FfiError`] when `libass` refuses the header.
    pub(crate) fn feed(&mut self, mut feeding: Feeding<'_>) -> Result<Arrived, FfiError> {
        let mut arrived = Arrived::default();
        let mut batch = Vec::new();
        loop {
            self.after = feeding.store.arrived(feeding.track, self.after, &mut batch);
            if batch.is_empty() {
                return Ok(arrived);
            }
            for packet in &batch {
                let in_file = packet.start.as_nanos().saturating_sub(packet.shift);
                let identity = (packet.segment, in_file, packet.duration, packet.hash);
                if let Some(&start) = self.lines.get(&identity) {
                    arrived.stale |= start != packet.start;
                } else {
                    self.lines.insert(identity, packet.start);
                    let start = self.line(&mut feeding, packet)?;
                    arrived.earliest = arrived.earliest.into_iter().chain(start).min();
                }
            }
        }
    }

    /// Feeds one packet; returns where its line starts, when it gave one.
    fn line(
        &mut self,
        feeding: &mut Feeding<'_>,
        packet: &Arc<StoredPacket>,
    ) -> Result<Option<MediaTime>, FfiError> {
        let Feeding {
            track,
            store,
            sources,
            session,
            style,
        } = feeding;
        let start = packet.packet.pts().map_or(packet.start, |pts| {
            MediaTime::from_nanos(pts.as_nanos().saturating_add(packet.shift))
        });
        match sources.get(store, *track, packet.segment) {
            Some(SubtitleSource::Ass(header)) => {
                self.head(session, || Cow::Borrowed(header)).map(|()| {
                    let duration = packet.duration.unwrap_or(DEFAULT_DURATION);
                    let data = packet.packet.data();
                    let apart = part_order(data, packet.segment);
                    chunk(session, apart.as_deref().unwrap_or(data), start, duration);
                    Some(start)
                })
            }
            Some(SubtitleSource::Text(decoder)) => {
                let header = || {
                    let play_res = play_res(decoder.subtitle_header());
                    Cow::Owned(stream_header(*style, play_res).into_bytes())
                };
                self.head(session, header)
                    .map(|()| self.decoded(session, decoder, packet, start))
            }
            _ => Ok(None),
        }
    }

    /// Gives the track its header, once.
    fn head<'a>(
        &mut self,
        session: &mut Session,
        header: impl FnOnce() -> Cow<'a, [u8]>,
    ) -> Result<(), FfiError> {
        if !self.headed {
            session.codec_private(&header())?;
            self.headed = true;
        }
        Ok(())
    }

    /// Decodes a text packet and feeds its lines; returns where they start. A packet that does not decode is left out.
    fn decoded(
        &mut self,
        session: &mut Session,
        decoder: &mut SubtitleDecoder,
        packet: &StoredPacket,
        start: MediaTime,
    ) -> Option<MediaTime> {
        let subtitle = decoder.decode(&packet.packet).ok().flatten()?;
        let offset = subtitle.start_offset();
        let start = MediaTime::from_nanos(start.as_nanos().saturating_add(offset.as_nanos()));
        let duration = lasts(subtitle.end_offset(), offset, packet.duration);
        for rect in subtitle.rects() {
            // A text decoder gives ASS lines.
            if let SubtitleRect::Ass(line) = rect
                && let Some(line) = renumber(line, self.order)
            {
                self.order += 1;
                chunk(session, &line, start, duration);
            }
        }
        Some(start)
    }
}

/// Adds one event to the track. `libass` refuses only one that is far too long, which is then left out.
fn chunk(session: &mut Session, line: &[u8], start: MediaTime, duration: MediaTime) {
    let _ = session.chunk(line, start.as_millis(), duration.as_millis());
}

/// The line with its first field, the `ReadOrder`, replaced by `order`; `None` for one without fields. `FFmpeg` starts
/// again at 0 after a flush, and `libass` drops a `ReadOrder` that it has seen.
pub(crate) fn renumber(line: &[u8], order: u64) -> Option<Vec<u8>> {
    let comma = line.iter().position(|&byte| byte == b',')?;
    let mut renumbered = order.to_string().into_bytes();
    renumbered.extend_from_slice(&line[comma..]);
    Some(renumbered)
}

/// The ASS line of a later part, numbered apart from the other parts: they share one track, and each counts its
/// `ReadOrder` from 0. Its own number counts to 20 bits. `None` where the line stays as it is: in the first part, or
/// without a number.
pub(crate) fn part_order(line: &[u8], segment: usize) -> Option<Vec<u8>> {
    let comma = line.iter().position(|&byte| byte == b',')?;
    let order: u64 = str::from_utf8(&line[..comma]).ok()?.parse().ok()?;
    let part = segment as u64 * PART_ORDERS;
    (segment > 0)
        .then(|| renumber(line, part + order % PART_ORDERS))
        .flatten()
}

/// How long a decoded line shows: from its start offset to its end offset, else as long as its packet, else 5 s.
pub(crate) fn lasts(
    end: Option<MediaTime>,
    start: MediaTime,
    duration: Option<MediaTime>,
) -> MediaTime {
    let offsets =
        end.map(|end| MediaTime::from_nanos(end.as_nanos().saturating_sub(start.as_nanos())));
    offsets.or(duration).unwrap_or(DEFAULT_DURATION)
}

/// The file of `track`, when it is a sidecar.
pub(crate) fn sidecar_path(playable: &Playable, track: TrackId) -> Option<&VPath> {
    playable.tracks().iter().find_map(|of| match &of.source {
        TrackSource::Sidecar(path) if of.id == track => Some(path),
        _ => None,
    })
}

/// The format that the name of a sidecar says.
fn format(path: &VPath) -> Option<SubtitleFormat> {
    let extension = path.path().rsplit_once('.');
    extension.and_then(|(_, extension)| SubtitleFormat::from_extension(extension))
}

/// Whether `track` is a sidecar that is written in the viewer's style.
pub(crate) fn is_styled_sidecar(playable: &Playable, track: TrackId) -> bool {
    let format = sidecar_path(playable, track).and_then(format);
    format.is_some_and(|format| !matches!(format, SubtitleFormat::Ass | SubtitleFormat::Ssa))
}

/// What a script that `libass` does not load gives.
pub(crate) fn refused(error: FfiError) -> PlaybackError {
    match error {
        FfiError::OutOfMemory => PlaybackError::Failed,
        other => invalid(other),
    }
}

/// What a sidecar that is damaged, or too large, gives.
fn invalid<E>(_: E) -> PlaybackError {
    PlaybackError::InvalidData
}

/// The sidecar at `path` as a script that `libass` loads: an ASS file as it is, another one written in `style`.
/// `None` when the read was interrupted. `frame_rate` counts for a file of frame numbers that names none.
///
/// # Errors
/// [`PlaybackError`] when the file cannot be read, is too large or damaged, or its name says no known format.
pub(crate) fn sidecar_script(
    path: &VPath,
    opener: &Opener,
    interrupt: &Interrupt,
    style: TextStyle,
    frame_rate: Option<f64>,
) -> Result<Option<String>, PlaybackError> {
    let format = format(path).ok_or(PlaybackError::UnsupportedCodec)?;
    match read(path, opener, interrupt) {
        Ok(bytes) => bytes
            .ok_or(PlaybackError::InvalidData)
            .and_then(|bytes| decode(&bytes).map_err(invalid))
            .and_then(|text| script(format, text, style, frame_rate))
            .map(Some),
        Err(SourceError::Interrupted) => Ok(None),
        Err(error) => Err(PlaybackError::Source(error)),
    }
}

/// The bytes of the file, up to a little more than `decode` takes, so that it refuses one that is too large. `None`,
/// without a read, when the source says that it is.
fn read(
    path: &VPath,
    opener: &Opener,
    interrupt: &Interrupt,
) -> Result<Option<Vec<u8>>, SourceError> {
    let mut source = opener(path, interrupt.clone())?;
    if source
        .size()
        .is_some_and(|size| size > MAX_TEXT_BYTES as u64)
    {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    let mut part = vec![0; SIDECAR_PART];
    while bytes.len() <= MAX_TEXT_BYTES {
        let read = source.read_at(bytes.len() as u64, &mut part)?;
        if read == 0 {
            break;
        }
        // A source that claims more than it had room for is taken for a full one.
        bytes.extend_from_slice(&part[..read.min(part.len())]);
    }
    Ok(Some(bytes))
}

/// The text of a sidecar as an ASS script.
fn script(
    format: SubtitleFormat,
    text: String,
    style: TextStyle,
    frame_rate: Option<f64>,
) -> Result<String, PlaybackError> {
    let cues = match format {
        SubtitleFormat::Ass | SubtitleFormat::Ssa => return Ok(text),
        SubtitleFormat::Srt => srt::parse(&text),
        SubtitleFormat::WebVtt => webvtt::parse(&text),
        SubtitleFormat::Ttml => ttml::parse(&text),
        SubtitleFormat::MicroDvd => frame_rate.map_or_else(
            || microdvd::parse(&text),
            |rate| microdvd::parse_with_frame_rate(&text, rate),
        ),
    };
    cues.map(|cues| ass_writer::write(&cues, style))
        .map_err(invalid)
}
