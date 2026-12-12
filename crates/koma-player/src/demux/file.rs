//! One open file, and the way to a place in it.

use std::collections::VecDeque;
use std::mem;

use koma_core::{Interrupt, MediaTime, RandomAccess};
use koma_ffmpeg::{Demuxer, FfmpegError, MediaInfo, Packet};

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
        let audio = streams.audio.filter(|_| exact);
        let active: Vec<_> = streams.video.into_iter().chain(audio).collect();
        self.demuxer.set_active_streams(&active);
        let is_beginning = target <= self.info().start_time.unwrap_or_default();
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
        if picture.is_some_and(Packet::is_keyframe) {
            self.hold(&mut held);
            return Ok(held);
        }
        for back in BACK {
            self.demuxer.seek(before(target, back))?;
            if let Some(held) = self.since_keyframe(video, target)? {
                return Ok(held);
            }
        }
        // Decoding begins at the next keyframe then.
        self.demuxer.seek(target).map(|()| VecDeque::new())
    }

    /// The packets from here to `target`, without the pictures before the last keyframe. `None` when there is no keyframe.
    fn since_keyframe(
        &mut self,
        video: usize,
        target: MediaTime,
    ) -> Result<Option<VecDeque<Packet>>, FfmpegError> {
        let mut held = VecDeque::new();
        let (mut is_first, mut found) = (true, false);
        while let Some(picture) = self.next_picture(video, target, &mut held)? {
            // With no picture before it, the first one is what the target shows.
            let fits = mem::take(&mut is_first) || picture.pts() <= Some(target);
            // What is decoded later is shown later too.
            let is_past = time(picture) >= Some(target);
            if fits && picture.is_keyframe() {
                held.retain(|packet| packet.stream_index() != video);
                found = true;
            }
            if found {
                self.hold(&mut held);
            }
            if is_past {
                break;
            }
        }
        Ok(Some(held).filter(|_| found))
    }

    /// Reads up to the next packet of `video`, which stays in `packet`; those of the sound go to `held`. `None` at the end of the file, and when the
    /// sound is far past `target`.
    fn next_picture(
        &mut self,
        video: usize,
        target: MediaTime,
        held: &mut VecDeque<Packet>,
    ) -> Result<Option<&Packet>, FfmpegError> {
        while self.demuxer.read_packet(&mut self.packet)? {
            if self.packet.stream_index() == video {
                return Ok(Some(&self.packet));
            }
            let is_far = is_far(&self.packet, target);
            self.hold(held);
            if is_far {
                break;
            }
        }
        Ok(None)
    }

    /// Moves the packet to `held`. Without memory for another one it is lost, like a damaged one.
    fn hold(&mut self, held: &mut VecDeque<Packet>) {
        let fresh = Packet::new().ok();
        held.extend(fresh.map(|fresh| mem::replace(&mut self.packet, fresh)));
    }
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
    use super::*;
    use crate::test_media::{H264_AAC_TS, demuxer};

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
