//! One open file, and the way to a place in it.

use std::collections::VecDeque;
use std::mem;

use koma_core::{Interrupt, MediaTime, RandomAccess};
use koma_ffmpeg::{Demuxer, FfmpegError, MediaInfo, Packet, StreamKind};

/// How long before the place reading begins without a picture: sound decoders need a few packets to get going.
const RUN_UP: i64 = 100_000_000;

/// How far back to look for a keyframe, one after the other, where the file has no index.
const BACK: [i64; 3] = [2_000_000_000, 5_000_000_000, 10_000_000_000];

/// How far to read for a picture before playback goes on without one.
const AHEAD: i64 = 10_000_000_000;

/// The streams that play, by their index in the file.
#[derive(Clone, Copy, Debug)]
pub(super) struct Streams {
    pub(super) video: Option<usize>,
    pub(super) audio: Option<usize>,
}

/// An open file of the Playable.
pub(super) struct File {
    pub(super) segment: usize,
    pub(super) demuxer: Demuxer,
    /// The packet read last.
    pub(super) packet: Packet,
    /// Subtitle packets set aside while searching, for the store. They are not held back with the others.
    pub(super) subtitles: VecDeque<Packet>,
    /// Nothing has been read since it was opened.
    untouched: bool,
}

impl File {
    pub(super) fn open(
        segment: usize,
        source: Box<dyn RandomAccess>,
        interrupt: Interrupt,
    ) -> Result<Self, FfmpegError> {
        Demuxer::open(source, interrupt).and_then(|demuxer| {
            Packet::new().map(|packet| Self {
                segment,
                demuxer,
                packet,
                subtitles: VecDeque::new(),
                untouched: true,
            })
        })
    }

    pub(super) fn info(&self) -> &MediaInfo {
        self.demuxer.info()
    }

    /// Goes to `target`, so that decoding from there gives what belongs to it, or, unless `exact`, to the nearest keyframe. Returns the packets read
    /// on the way that belong to it; they come before those still to read.
    pub(super) fn place(
        &mut self,
        target: MediaTime,
        streams: Streams,
        exact: bool,
    ) -> Result<VecDeque<Packet>, FfmpegError> {
        self.activate(streams, exact);
        let is_beginning = self.is_beginning(target);
        if !(mem::take(&mut self.untouched) && is_beginning) {
            let back = match streams.video {
                // Well before everything, because a seek to the first time itself can miss the first packets.
                _ if is_beginning => AHEAD,
                Some(_) => 0,
                None => RUN_UP,
            };
            self.demuxer.seek(before(target, back))?;
        }
        match streams.video {
            Some(video) if !exact => self.next_keyframe(video, target),
            Some(video) if !is_beginning => self.keyframe_before(video, target),
            _ => Ok(VecDeque::new()),
        }
    }

    /// Goes to `target` like [`place`](Self::place), in a file just opened, by reading up to it. That takes longer, but works where FFmpeg cannot
    /// seek. Unless `exact` there is no picture.
    pub(super) fn read_to(
        &mut self,
        target: MediaTime,
        streams: Streams,
        exact: bool,
    ) -> Result<VecDeque<Packet>, FfmpegError> {
        self.untouched = false;
        self.activate(streams, exact);
        match streams.video {
            Some(video) if exact && !self.is_beginning(target) => {
                self.since_keyframe(video, target).map(|(_, held)| held)
            }
            _ => Ok(VecDeque::new()),
        }
    }

    /// Reads only the streams that play, no sound while the viewer drags, and every subtitle.
    fn activate(&mut self, streams: Streams, exact: bool) {
        let audio = streams.audio.filter(|_| exact);
        let all = self.info().streams.iter().map(|stream| stream.index);
        let subtitles = all.filter(|stream| self.is_subtitle(*stream));
        let played = streams.video.into_iter().chain(audio);
        let active: Vec<_> = played.chain(subtitles).collect();
        self.demuxer.set_active_streams(&active);
    }

    /// Whether `stream` of the file holds subtitles.
    pub(super) fn is_subtitle(&self, stream: usize) -> bool {
        let info = self.info().streams.get(stream);
        info.is_some_and(|info| info.kind == StreamKind::Subtitle)
    }

    /// Whether `target` is the beginning of the file.
    fn is_beginning(&self, target: MediaTime) -> bool {
        target <= self.info().start_time.unwrap_or_default()
    }

    /// The first keyframe from here on.
    fn next_keyframe(
        &mut self,
        video: usize,
        target: MediaTime,
    ) -> Result<VecDeque<Packet>, FfmpegError> {
        let mut held = VecDeque::new();
        while let Some(picture) = self.next_picture(video, target, &mut held)? {
            if picture.is_keyframe() {
                self.hold(&mut held);
                break;
            }
            if is_far(picture, target) {
                break;
            }
        }
        Ok(held)
    }

    /// The packets from the keyframe that `target` needs. Most files have an index and lead straight to it. MPEG-TS has none, so the keyframe is
    /// searched from further and further back.
    fn keyframe_before(
        &mut self,
        video: usize,
        target: MediaTime,
    ) -> Result<VecDeque<Packet>, FfmpegError> {
        let mut held = VecDeque::new();
        let picture = self.next_picture(video, target, &mut held)?;
        if picture.is_some_and(|picture| picture.is_keyframe() && picture.pts() <= Some(target)) {
            self.hold(&mut held);
            return Ok(held);
        }
        for back in BACK {
            self.demuxer.seek(before(target, back))?;
            if let (true, held) = self.since_keyframe(video, target)? {
                return Ok(held);
            }
        }
        // Decoding begins at the next keyframe then.
        self.demuxer.seek(target).map(|()| VecDeque::new())
    }

    /// The packets from here to `target`, without the pictures before the last keyframe and the sound long before `target`, and whether there is a
    /// keyframe. Without one there are no pictures.
    fn since_keyframe(
        &mut self,
        video: usize,
        target: MediaTime,
    ) -> Result<(bool, VecDeque<Packet>), FfmpegError> {
        let mut held = VecDeque::new();
        let early = before(target, AHEAD);
        let (mut is_first, mut found) = (true, false);
        while let Some(picture) = self.next_picture(video, target, &mut held)? {
            // With no picture before it, the first one is what the target shows.
            let fits = mem::take(&mut is_first) || picture.pts() <= Some(target);
            // What is decoded later is shown later too.
            let is_past = time(picture) >= Some(target);
            if fits && picture.is_keyframe() {
                held.retain(|packet| packet.stream_index() != video && time(packet) >= Some(early));
                found = true;
            }
            if found {
                self.hold(&mut held);
            }
            if is_past {
                break;
            }
        }
        Ok((found, held))
    }

    /// Reads up to the next packet of `video`, which stays in `packet`; those of the sound go to `held`, those of subtitles to
    /// `subtitles`. `None` at the end of the file, and when the sound is far past `target`.
    fn next_picture(
        &mut self,
        video: usize,
        target: MediaTime,
        held: &mut VecDeque<Packet>,
    ) -> Result<Option<&Packet>, FfmpegError> {
        while self.demuxer.read_packet(&mut self.packet)? {
            let stream = self.packet.stream_index();
            if stream == video {
                return Ok(Some(&self.packet));
            }
            if self.is_subtitle(stream) {
                self.set_aside();
                continue;
            }
            let is_far = is_far(&self.packet, target);
            self.hold(held);
            if is_far {
                break;
            }
        }
        Ok(None)
    }

    /// Moves the packet to `held`.
    fn hold(&mut self, held: &mut VecDeque<Packet>) {
        move_out(&mut self.packet, held);
    }

    /// Moves the packet, of a subtitle stream, to `subtitles`.
    pub(super) fn set_aside(&mut self) {
        move_out(&mut self.packet, &mut self.subtitles);
    }
}

/// Moves the packet into `to`, and leaves an empty one. Without memory for that it is lost, like a damaged one.
fn move_out(packet: &mut Packet, to: &mut VecDeque<Packet>) {
    let fresh = Packet::new().ok();
    to.extend(fresh.map(|fresh| mem::replace(packet, fresh)));
}

/// When the packet is decoded, the order in which a file holds them.
pub(super) fn time(packet: &Packet) -> Option<MediaTime> {
    packet.dts().or(packet.pts())
}

/// Whether the packet lies so far behind `target` that it does not help there.
fn is_far(packet: &Packet, target: MediaTime) -> bool {
    time(packet) >= Some(before(target, -AHEAD))
}

fn before(time: MediaTime, by: i64) -> MediaTime {
    MediaTime::from_nanos(time.as_nanos().saturating_sub(by))
}

#[cfg(test)]
mod tests {
    use koma_core::fakes::MemoryRandomAccess;

    use super::*;
    use crate::test_media::{H264_AAC_TS, SUBS_BITMAP_MKV, demuxer, ts};

    #[test]
    fn reading_up_to_a_place_keeps_ten_seconds_of_sound() {
        let clip: Vec<_> = (0..8)
            .flat_map(|n| ts::shifted(H264_AAC_TS, n * 2, n * 2))
            .collect();
        let held = |target, exact| {
            let interrupt = Interrupt::new();
            let source = MemoryRandomAccess::new(clip.clone(), interrupt.clone());
            let mut file = File::open(0, Box::new(source), interrupt).unwrap();
            let streams = Streams {
                video: Some(0),
                audio: Some(1),
            };
            file.read_to(target, streams, exact).unwrap()
        };
        let times = |held: &VecDeque<Packet>, stream| {
            let of = |packet: &&Packet| packet.stream_index() == stream;
            held.iter().filter(of).filter_map(time).collect::<Vec<_>>()
        };
        let far = MediaTime::from_millis(15_500).unwrap();
        let sound = times(&held(far, true), 1);
        // From the packet on that begins exactly 10 s before the place.
        let first = sound[5];
        let exact = held(before(first, -AHEAD), true);
        assert_eq!(times(&exact, 1)[0], first);
        // Pictures come from the last keyframe on.
        let pictures = exact.iter().filter(|packet| packet.stream_index() == 0);
        let keys: Vec<_> = pictures.map(Packet::is_keyframe).collect();
        assert!(keys[0] && keys.len() < 30, "{keys:?}");
        assert_eq!(keys.iter().filter(|key| **key).count(), 1);
        // Nothing is read for a picture while the viewer drags, nor at the beginning, where the file already is.
        assert!(held(far, false).is_empty());
        assert!(held(MediaTime::ZERO, true).is_empty());
    }

    #[test]
    fn subtitles_neither_wait_with_the_rest_nor_end_the_search() {
        let open = || {
            let interrupt = Interrupt::new();
            let source = MemoryRandomAccess::new(SUBS_BITMAP_MKV.to_vec(), interrupt.clone());
            koma_ffmpeg::init().unwrap();
            File::open(0, Box::new(source), interrupt).unwrap()
        };
        let streams = Streams {
            video: Some(0),
            audio: None,
        };
        let mut file = open();
        file.activate(streams, true);
        // So far before everything that whatever else is read would end the search.
        let before = MediaTime::from_millis(-20_000).unwrap();
        let mut held = VecDeque::new();
        let mut pictures = 0;
        while file.next_picture(0, before, &mut held).unwrap().is_some() {
            pictures += 1;
        }
        assert_eq!((pictures, held.len(), file.subtitles.len()), (50, 0, 10));

        let mut file = open();
        let place = MediaTime::from_millis(1_500).unwrap();
        let held = file.read_to(place, streams, true).unwrap();
        assert!(held.iter().all(|packet| packet.stream_index() == 0));
        assert!(!held.is_empty() && !file.subtitles.is_empty());
    }

    #[test]
    fn far_is_ten_seconds_behind_the_place() {
        let mut packet = Packet::new().unwrap();
        // Without a time nobody knows.
        assert!(!is_far(&packet, MediaTime::from_nanos(i64::MIN)));
        demuxer(H264_AAC_TS).read_packet(&mut packet).unwrap();
        let at = time(&packet).unwrap();
        let place = before(at, 10_000_000_000);
        assert!(is_far(&packet, place));
        assert!(!is_far(&packet, before(place, -1)));
    }
}
