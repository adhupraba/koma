//! Bitmap subtitles: the pictures a decoder gives, and when each of them shows.
//!
//! The packets of the selected track are decoded as far as shortly after the last upcoming picture, each once, from
//! [`LOOK_BACK`] before the picture to draw. A decoder builds on the packets before, so going back, a jump of more than
//! [`LOOK_BACK`] forward, a new epoch and a packet that turns up among those already decoded start all over. All times
//! here are cue times.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use koma_core::{MediaTime, TrackId};
use koma_ffmpeg::{FfmpegError, SubtitleRect};
use koma_subs::bitmap::BitmapImage;

use super::store::{StoredPacket, SubtitleStore};
use super::text::{Identity, Sources, identity};
use super::{SubtitleSource, VideoGeometry};

/// How much decode time before the picture is decoded to find the cue that shows on it: 60 s.
pub(crate) const LOOK_BACK: i64 = 60_000_000_000;

/// How far past the latest upcoming picture time packets are decoded: 1 s. A packet can be decoded a little after the
/// time it shows at.
pub(crate) const LOOK_AHEAD: i64 = 1_000_000_000;

/// How far past the picture to draw the latest upcoming time is believed: 10 s. A wrong time further ahead would decode
/// so much that the pictures no longer fit in [`TIMELINE_LIMIT`].
const MOST_AHEAD: i64 = 10_000_000_000;

/// The most bytes of decoded pictures kept: 64 MiB.
pub(crate) const TIMELINE_LIMIT: usize = 67_108_864;

/// What a bitmap track shows from a time on.
pub(crate) struct BitmapCue {
    /// The cue time it shows from.
    pub(crate) start: MediaTime,
    /// The cue time it goes at; `None` when it stays until the next one.
    pub(crate) end: Option<MediaTime>,
    /// The size of the picture that `images` are placed in.
    pub(crate) source: (u32, u32),
    /// Nothing, for one that only clears the one before.
    pub(crate) images: Vec<BitmapImage>,
}

/// The decoded cues, by start.
pub(crate) struct Timeline {
    limit: usize,
    cues: BTreeMap<MediaTime, BitmapCue>,
}

impl Timeline {
    /// An empty one for at most `limit` bytes of pictures.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            cues: BTreeMap::new(),
        }
    }

    /// Takes a cue, in place of one with the same start, and forgets those that ended by `at`. One that takes the
    /// pictures over the limit is kept without them.
    pub(crate) fn push(&mut self, cue: BitmapCue, at: MediaTime) {
        let start = cue.start;
        self.cues.insert(start, cue);
        // All that start before the one on at `at` have ended.
        if let Some((&current, _)) = self.cues.range(..=at).next_back() {
            self.cues = self.cues.split_off(&current);
        }
        let first = self.cues.first_entry();
        if let Some(first) = first.filter(|first| first.get().end.is_some_and(|end| end <= at)) {
            first.remove();
        }
        let images = self.cues.values().flat_map(|cue| &cue.images);
        let bytes: usize = images.map(size).sum();
        if bytes > self.limit
            && let Some(cue) = self.cues.get_mut(&start)
        {
            cue.images = Vec::new();
        }
    }

    /// The cue with pictures that shows at `at`: the last one that has started, until its end.
    pub(crate) fn active(&self, at: MediaTime) -> Option<&BitmapCue> {
        let begun = self.cues.range(..=at).next_back();
        begun
            .map(|(_, cue)| cue)
            .filter(|cue| cue.end.is_none_or(|end| at < end) && !cue.images.is_empty())
    }

    /// Forgets all cues.
    pub(crate) fn clear(&mut self) {
        self.cues.clear();
    }
}

/// The bytes of a picture.
fn size(image: &BitmapImage) -> usize {
    image.width as usize * image.height as usize * 4
}

/// The pictures of a subtitle, up to the first that takes them over `limit` bytes, so that a damaged file cannot ask
/// for much more.
fn images<'a>(rects: impl Iterator<Item = SubtitleRect<'a>>, limit: usize) -> Vec<BitmapImage> {
    let mut total = 0;
    rects
        .filter_map(|rect| match rect {
            SubtitleRect::Bitmap(rect) => BitmapImage::from_indexed(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                rect.stride,
                rect.indices,
                rect.palette,
            ),
            SubtitleRect::Ass(_) => None,
        })
        .take_while(|image| {
            let fits = total <= limit;
            total += size(image);
            fits
        })
        .collect()
}

/// What a decoder says about when its subtitle shows.
struct Times {
    /// Its presentation time in the file.
    pts: Option<MediaTime>,
    /// How long after that it appears.
    start: MediaTime,
    /// How long after that it goes.
    end: Option<MediaTime>,
}

impl Times {
    /// From when until when it shows, for a packet at `packet` that lies `shift` nanoseconds after its file time and
    /// lasts `duration`.
    fn span(
        &self,
        packet: MediaTime,
        shift: i64,
        duration: Option<MediaTime>,
    ) -> (MediaTime, Option<MediaTime>) {
        let after =
            |from: MediaTime, by: i64| MediaTime::from_nanos(from.as_nanos().saturating_add(by));
        let base = self.pts.map_or(packet, |pts| after(pts, shift));
        let start = after(base, self.start.as_nanos());
        let end = self.end.map(|end| after(base, end.as_nanos()));
        let lasts = || duration.map(|duration| after(start, duration.as_nanos()));
        (start, end.or_else(lasts))
    }
}

/// Where the packets come from, and what is wanted of them.
pub(crate) struct Supply<'a> {
    pub(crate) track: TrackId,
    pub(crate) store: &'a SubtitleStore,
    pub(crate) sources: &'a mut Sources,
    /// The epoch of the pictures.
    pub(crate) epoch: u32,
    /// The cue time of the picture to draw.
    pub(crate) at: MediaTime,
    /// The cue time of the latest upcoming picture.
    pub(crate) latest: MediaTime,
    /// The cue time of the last picture drawn, while what was drawn counts.
    pub(crate) drawn: Option<MediaTime>,
}

/// The decoded state of a selected bitmap track.
pub(crate) struct Bitmaps {
    pub(crate) timeline: Timeline,
    /// The number of the last packet that arrived.
    arrived: u64,
    /// `None` when the decoders have to start afresh.
    pass: Option<Pass>,
}

/// What was decoded since the decoders started.
struct Pass {
    epoch: u32,
    /// The cue time of the last picture.
    at: MediaTime,
    /// Where in the store to go on.
    next: (MediaTime, u64),
    /// The start in the store of every packet that was decoded.
    known: HashMap<Identity, MediaTime>,
}

/// The earliest start of the packets that count for the picture at `at`.
fn floor(at: MediaTime) -> MediaTime {
    MediaTime::from_nanos(at.as_nanos().saturating_sub(LOOK_BACK))
}

impl Default for Bitmaps {
    fn default() -> Self {
        Self {
            timeline: Timeline::new(TIMELINE_LIMIT),
            arrived: 0,
            pass: None,
        }
    }
}

impl Bitmaps {
    /// Decodes what the picture to draw and those after it need. `true` when what was drawn can be wrong now.
    ///
    /// # Errors
    /// What [`Sources::flush`] gives; the next call tries it again.
    pub(crate) fn supply(&mut self, mut supply: Supply<'_>) -> Result<bool, FfmpegError> {
        let stale = self.arrived(&supply);
        // A picture can stay on the screen of a hidden window for long, and then the time jumps. What lies between is not
        // decoded past the look-back: the decoders start afresh, as for a seek.
        let kept = self.pass.take().filter(|pass| {
            !stale
                && pass.epoch == supply.epoch
                && pass.at <= supply.at
                && pass.at >= floor(supply.at)
        });
        let start = || {
            self.timeline.clear();
            supply.sources.flush(supply.track).map(|()| Pass {
                epoch: supply.epoch,
                at: supply.at,
                next: (floor(supply.at), 0),
                known: HashMap::new(),
            })
        };
        let pass = kept.map_or_else(start, Ok);
        pass.map(|mut pass| {
            pass.at = supply.at;
            let late = self.decode(&mut pass, &mut supply);
            self.pass = Some(pass);
            stale || late
        })
    }

    /// Looks at what has arrived since the last call. `true` when a decoded packet now is at another start, or one has
    /// come among those decoded.
    fn arrived(&mut self, supply: &Supply<'_>) -> bool {
        let mut stale = false;
        let mut batch = Vec::new();
        loop {
            self.arrived = supply.store.arrived(supply.track, self.arrived, &mut batch);
            if batch.is_empty() {
                return stale;
            }
            if let Some(pass) = &self.pass {
                stale |= batch
                    .iter()
                    .any(|packet| pass.is_upset_by(packet, supply.at));
            }
        }
    }

    /// Decodes the packets of the window that are left. `true` when one shows on a picture that was drawn.
    fn decode(&mut self, pass: &mut Pass, supply: &mut Supply<'_>) -> bool {
        let believed = supply.at.as_nanos().saturating_add(MOST_AHEAD);
        let latest = supply.latest.as_nanos().min(believed);
        let to = MediaTime::from_nanos(latest.saturating_add(LOOK_AHEAD));
        let mut late = false;
        let mut batch = Vec::new();
        loop {
            pass.next = supply.store.window(supply.track, pass.next, to, &mut batch);
            if batch.is_empty() {
                return late;
            }
            for packet in &batch {
                // One that was read again is decoded once. One replaced just now keeps its old start here, so that
                // the next look at what arrived sees it.
                if let Entry::Vacant(known) = pass.known.entry(identity(packet)) {
                    known.insert(packet.start);
                    if let Some(cue) = cue(supply, packet) {
                        late |= supply.drawn.is_some_and(|drawn| cue.start <= drawn);
                        self.timeline.push(cue, supply.at);
                    }
                }
            }
        }
    }
}

impl Pass {
    /// Whether this packet, which has arrived, makes what was decoded wrong.
    fn is_upset_by(&self, packet: &StoredPacket, at: MediaTime) -> bool {
        match self.known.get(&identity(packet)) {
            Some(&start) => start != packet.start,
            None => packet.start >= floor(at) && (packet.start, packet.number) < self.next,
        }
    }
}

/// The size of the picture that the images of a cue are placed in: the one the decoder gives, else the video's.
fn source_size(frame: Option<(u32, u32)>, video: Option<VideoGeometry>) -> (u32, u32) {
    let coded = video.map(|video| (video.width, video.height));
    frame.or(coded).unwrap_or_default()
}

/// The cue that a packet gives. A packet that does not decode, or that is not for a bitmap decoder, gives none.
fn cue(supply: &mut Supply<'_>, packet: &Arc<StoredPacket>) -> Option<BitmapCue> {
    let source = supply
        .sources
        .get(supply.store, supply.track, packet.segment);
    let Some(SubtitleSource::Bitmap(decoder)) = source else {
        return None;
    };
    let subtitle = decoder.decode(&packet.packet).ok().flatten()?;
    let times = Times {
        pts: subtitle.pts(),
        start: subtitle.start_offset(),
        end: subtitle.end_offset(),
    };
    let (start, end) = times.span(packet.start, packet.shift, packet.duration);
    let video = supply.store.video_at(packet.start);
    // One that is over already is forgotten at once, so its pictures are not converted. It was decoded all the same,
    // because the packets after it build on it.
    let is_over = end.is_some_and(|end| end <= supply.at);
    Some(BitmapCue {
        start,
        end,
        source: source_size(decoder.frame_size(), video),
        images: if is_over {
            Vec::new()
        } else {
            images(subtitle.rects(), TIMELINE_LIMIT)
        },
    })
}

#[cfg(test)]
mod tests {
    use koma_ffmpeg::BitmapRect;
    use koma_subs::{VideoColour, VideoMatrix};

    use super::*;

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    fn image() -> BitmapImage {
        BitmapImage::from_indexed(0, 0, 2, 2, 2, &[0; 4], &[u32::MAX]).unwrap()
    }

    /// A cue with one picture of 16 bytes, or none.
    fn cue(start: i64, end: Option<i64>, images: usize) -> BitmapCue {
        BitmapCue {
            start: ms(start),
            end: end.map(ms),
            source: (320, 240),
            images: vec![image(); images],
        }
    }

    /// The start of the cue that shows at each of these times.
    fn shows(timeline: &Timeline, at: &[i64]) -> Vec<Option<i64>> {
        at.iter()
            .map(|&at| timeline.active(ms(at)).map(|cue| cue.start.as_millis()))
            .collect()
    }

    #[test]
    fn a_cue_lasts_until_its_end_or_the_next() {
        let mut timeline = Timeline::new(TIMELINE_LIMIT);
        timeline.push(cue(100, Some(300), 1), ms(0));
        timeline.push(cue(400, None, 1), ms(0));
        timeline.push(cue(600, Some(700), 1), ms(0));
        let at = [99, 100, 299, 300, 399, 400, 599, 600, 699, 700];
        let none = None;
        assert_eq!(
            shows(&timeline, &at),
            [
                none,
                Some(100),
                Some(100),
                none,
                none,
                Some(400),
                Some(400),
                Some(600),
                Some(600),
                none
            ]
        );
        // The next one ends a cue before its own end.
        timeline.push(cue(150, None, 1), ms(0));
        assert_eq!(shows(&timeline, &[149, 150]), [Some(100), Some(150)]);
        // One at the same start takes its place.
        timeline.push(cue(150, Some(160), 1), ms(0));
        assert_eq!(shows(&timeline, &[155, 160]), [Some(150), none]);
        timeline.clear();
        assert_eq!(shows(&timeline, &at), [none; 10]);
    }

    #[test]
    fn an_empty_cue_clears() {
        let mut timeline = Timeline::new(TIMELINE_LIMIT);
        timeline.push(cue(100, None, 1), ms(0));
        timeline.push(cue(200, None, 0), ms(0));
        assert_eq!(shows(&timeline, &[199, 200, 900]), [Some(100), None, None]);
    }

    #[test]
    fn ended_cues_are_forgotten_at_once() {
        // Those that ended by `at`: by their own end, or because the next one had started.
        let kept = |at: i64| {
            let mut timeline = Timeline::new(TIMELINE_LIMIT);
            timeline.push(cue(100, Some(200), 1), ms(0));
            timeline.push(cue(300, None, 1), ms(0));
            timeline.push(cue(500, Some(600), 1), ms(at));
            shows(&timeline, &[100, 300, 500])
        };
        assert_eq!(kept(199), [Some(100), Some(300), Some(500)]);
        assert_eq!(kept(200), [None, Some(300), Some(500)]);
        assert_eq!(kept(499), [None, Some(300), Some(500)]);
        assert_eq!(kept(500), [None, None, Some(500)]);
        assert_eq!(kept(600), [None, None, None]);
        // One that is over when it comes is not kept at all.
        let mut timeline = Timeline::new(TIMELINE_LIMIT);
        timeline.push(cue(100, Some(200), 1), ms(200));
        assert_eq!(shows(&timeline, &[150]), [None]);
    }

    #[test]
    fn a_cue_over_the_timeline_limit_shows_nothing() {
        let mut timeline = Timeline::new(32);
        timeline.push(cue(100, None, 1), ms(0));
        timeline.push(cue(200, None, 1), ms(0));
        assert_eq!(shows(&timeline, &[100, 200]), [Some(100), Some(200)]);
        // It still ends the one before.
        timeline.push(cue(300, None, 1), ms(0));
        assert_eq!(shows(&timeline, &[200, 300]), [Some(200), None]);
        // What has ended makes room first.
        timeline.push(cue(400, None, 2), ms(400));
        assert_eq!(shows(&timeline, &[400]), [Some(400)]);
        timeline.push(cue(500, None, 3), ms(500));
        assert_eq!(shows(&timeline, &[500]), [None]);
    }

    #[test]
    fn pictures_are_placed_in_the_decoders_size_or_else_the_videos() {
        let video = VideoGeometry {
            width: 720,
            height: 576,
            sample_aspect: (1, 1),
            colour: VideoColour {
                matrix: VideoMatrix::Bt601,
                full_range: false,
            },
            frame_rate: None,
        };
        assert_eq!(source_size(Some((320, 240)), Some(video)), (320, 240));
        assert_eq!(source_size(None, Some(video)), (720, 576));
        assert_eq!(source_size(None, None), (0, 0));
    }

    #[test]
    fn pictures_are_converted_up_to_the_first_over_the_limit() {
        let rect = SubtitleRect::Bitmap(BitmapRect {
            x: 1,
            y: 2,
            width: 2,
            height: 2,
            stride: 2,
            indices: &[0; 4],
            palette: &[u32::MAX],
        });
        let line = SubtitleRect::Ass(b"");
        let count = |limit| images([line, rect, rect, rect, rect].into_iter(), limit).len();
        // One more than fits tells the timeline that the cue is over its limit.
        assert_eq!(count(0), 1);
        assert_eq!(count(15), 1);
        assert_eq!(count(16), 2);
        assert_eq!(count(47), 3);
        assert_eq!(count(64), 4);
        let first = &images([rect].into_iter(), 16)[0];
        assert_eq!((first.x, first.y, first.width, first.height), (1, 2, 2, 2));
    }

    #[test]
    fn a_cue_runs_from_its_presentation_time_by_its_offsets_or_its_packet() {
        let span = |pts: Option<i64>, start, end: Option<i64>, duration: Option<i64>| {
            let times = Times {
                pts: pts.map(ms),
                start: ms(start),
                end: end.map(ms),
            };
            let (from, until) = times.span(ms(1_000), ms(10).as_nanos(), duration.map(ms));
            (from.as_millis(), until.map(MediaTime::as_millis))
        };
        assert_eq!(span(Some(200), 5, Some(300), Some(9)), (215, Some(510)));
        assert_eq!(span(Some(200), 5, None, Some(9)), (215, Some(224)));
        assert_eq!(span(None, 5, None, None), (1_005, None));
        assert_eq!(span(None, 5, Some(300), None), (1_005, Some(1_300)));
    }
}
