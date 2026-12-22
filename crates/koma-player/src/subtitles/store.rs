//! The packets and descriptions that wait for the thread that draws subtitles.
//!
//! The demux threads write, the subtitle thread reads. Packets, sources, fonts and geometry are locked apart, no method holds two
//! locks at once, and nothing calls FFmpeg under a lock: readers copy `Arc`s in batches and decoders leave the store.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hasher};
use std::iter;
use std::ops::Bound;
use std::sync::{Arc, Mutex, OnceLock};

use koma_core::{MediaTime, TrackId};
use koma_ffmpeg::Packet;

use super::{BATCH, Font, SubtitleSource, VideoGeometry, cost};
use crate::worker::{Wake, lock};

/// A subtitle packet of one track.
pub(crate) struct StoredPacket {
    /// The Playable time it is decoded at: its DTS, else its PTS.
    pub(crate) start: MediaTime,
    /// Playable time minus file time, in nanoseconds.
    pub(crate) shift: i64,
    /// How long it lasts, when the file says.
    pub(crate) duration: Option<MediaTime>,
    /// The segment of the Playable whose file it is from.
    pub(crate) segment: usize,
    /// The packet, with the times of the file.
    pub(crate) packet: Packet,
    /// The order of arrival, from 1; [`SubtitleStore::push`] fills it in.
    pub(crate) number: u64,
    /// A hash of the data; [`SubtitleStore::push`] fills it in.
    pub(crate) hash: u64,
}

/// The subtitles of one film as far as they have been read, at most so many bytes of packets.
pub(crate) struct SubtitleStore {
    limit: usize,
    packets: Mutex<Packets>,
    /// By track and segment. A source that was taken stays as `None`, so that it is not described again.
    sources: Mutex<HashMap<(TrackId, usize), Option<SubtitleSource>>>,
    fonts: OnceLock<Vec<Font>>,
    /// By segment: where it starts, and its video.
    video: Mutex<BTreeMap<usize, (MediaTime, VideoGeometry)>>,
    wake: Mutex<Wake>,
}

#[derive(Default)]
struct Packets {
    tracks: BTreeMap<TrackId, Entries>,
    /// What all entries cost.
    bytes: usize,
    /// The number of the last packet.
    number: u64,
    /// The track that is shown, and where.
    selected: Option<TrackId>,
    playhead: MediaTime,
    /// The epoch of the last `Go`.
    epoch: u32,
}

#[derive(Default)]
struct Entries {
    /// In the order of start, then arrival.
    by_start: BTreeMap<(MediaTime, u64), Arc<StoredPacket>>,
    /// The start of each number.
    by_number: BTreeMap<u64, MediaTime>,
    /// To find a packet that is read again.
    identities: BTreeSet<Identity>,
}

/// What a packet read again has in common with itself: its time in the file, the hash of its data, its duration and its
/// segment. Its start in the Playable can differ, because a jump of the times is closed anew at each reading. The number
/// at the end tells apart the entries that agree in all that.
type Identity = (i64, u64, Option<MediaTime>, usize, u64);

fn identity(packet: &StoredPacket, number: u64) -> Identity {
    let in_file = packet.start.as_nanos().saturating_sub(packet.shift);
    (
        in_file,
        packet.hash,
        packet.duration,
        packet.segment,
        number,
    )
}

impl Packets {
    /// The start and number of this packet, when the track has it already, at whatever start.
    fn find(&self, track: TrackId, packet: &StoredPacket) -> Option<(MediaTime, u64)> {
        let alike = identity(packet, 0)..=identity(packet, u64::MAX);
        self.tracks.get(&track).and_then(|entries| {
            let numbers = entries.identities.range(alike).map(|&(.., number)| number);
            let mut keys = numbers.filter_map(|number| {
                let start = entries.by_number.get(&number);
                start.map(|&start| (start, number))
            });
            // Other data can have the same hash.
            keys.find(|key| {
                let held = entries.by_start.get(key);
                held.is_some_and(|held| held.packet.data() == packet.packet.data())
            })
        })
    }

    fn add(&mut self, track: TrackId, mut packet: StoredPacket) {
        self.number += 1;
        packet.number = self.number;
        self.bytes = self.bytes.saturating_add(cost(&packet.packet));
        let entries = self.tracks.entry(track).or_default();
        entries.by_number.insert(packet.number, packet.start);
        entries.identities.insert(identity(&packet, packet.number));
        let key = (packet.start, packet.number);
        entries.by_start.insert(key, Arc::new(packet));
    }

    fn remove(&mut self, track: TrackId, key: (MediaTime, u64)) -> Option<Arc<StoredPacket>> {
        let removed = self.tracks.get_mut(&track).and_then(|entries| {
            entries.by_start.remove(&key).inspect(|packet| {
                entries.by_number.remove(&key.1);
                entries.identities.remove(&identity(packet, key.1));
            })
        });
        removed.inspect(|packet| self.bytes = self.bytes.saturating_sub(cost(&packet.packet)))
    }

    /// Takes out the packet that starts farthest from the playhead, of a track that is not selected while there is one.
    fn take_farthest(&mut self) -> Option<Arc<StoredPacket>> {
        let (selected, playhead) = (self.selected, self.playhead.as_nanos());
        let ends = self.tracks.iter().flat_map(|(id, entries)| {
            let first = entries.by_start.first_key_value();
            let ends = first.into_iter().chain(entries.by_start.last_key_value());
            ends.map(|(key, _)| (*id, *key))
        });
        let farthest = ends.max_by_key(|(id, (start, _))| {
            (Some(*id) != selected, start.as_nanos().abs_diff(playhead))
        });
        farthest.and_then(|(id, key)| self.remove(id, key))
    }
}

impl SubtitleStore {
    /// An empty store for at most `limit` bytes of packets.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            packets: Mutex::default(),
            sources: Mutex::default(),
            fonts: OnceLock::new(),
            video: Mutex::default(),
            wake: Mutex::default(),
        }
    }

    /// Takes a packet of `track`; `false` when it is there already. One that is there with another start is replaced. Over
    /// the limit the packet farthest from the playhead goes, which can be this one.
    pub(crate) fn push(&self, track: TrackId, mut packet: StoredPacket) -> bool {
        let mut hasher = DefaultHasher::new();
        hasher.write(packet.packet.data());
        packet.hash = hasher.finish();
        let mut packets = lock(&self.packets);
        let held = packets.find(track, &packet);
        if held.is_some_and(|(start, _)| start == packet.start) {
            return false;
        }
        let replaced = held.and_then(|key| packets.remove(track, key));
        packets.add(track, packet);
        let over: Vec<_> = iter::from_fn(|| {
            let is_over = packets.bytes > self.limit;
            is_over.then(|| packets.take_farthest()).flatten()
        })
        .collect();
        drop(packets);
        // Freeing them calls FFmpeg.
        drop((replaced, over));
        self.changed();
        true
    }

    /// Says what is shown and where, which decides what goes first. `at` is the epoch of a picture and its time; one from
    /// before the last `Go` does not move the playhead, and neither does `None`.
    pub(crate) fn watch(&self, selected: Option<TrackId>, at: Option<(u32, MediaTime)>) {
        let mut packets = lock(&self.packets);
        packets.selected = selected;
        if let Some((_, playhead)) = at.filter(|(epoch, _)| *epoch >= packets.epoch) {
            packets.playhead = playhead;
        }
    }

    /// Says where playback goes in `epoch`, before the packets from there arrive.
    pub(crate) fn set_playhead(&self, epoch: u32, playhead: MediaTime) {
        let mut packets = lock(&self.packets);
        packets.epoch = epoch;
        packets.playhead = playhead;
    }

    /// Whether the fonts of the film are kept.
    pub(crate) fn has_fonts(&self) -> bool {
        self.fonts.get().is_some()
    }

    /// Whether `track` is described in `segment`, also when the source has left.
    pub(crate) fn is_described(&self, track: TrackId, segment: usize) -> bool {
        lock(&self.sources).contains_key(&(track, segment))
    }

    /// The thread to wake after every change.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 11"))]
    pub(crate) fn set_wake(&self, wake: Wake) {
        *lock(&self.wake) = wake;
    }

    fn changed(&self) {
        lock(&self.wake).notify();
    }

    /// Keeps the fonts of the film. Only the first call counts.
    pub(crate) fn set_fonts(&self, fonts: Vec<Font>) {
        if self.fonts.set(fonts).is_ok() {
            self.changed();
        }
    }

    /// The fonts of the film.
    pub(crate) fn fonts(&self) -> Vec<Font> {
        self.fonts.get().cloned().unwrap_or_default()
    }

    /// Keeps how `track` is decoded in `segment`. Only the first call counts.
    pub(crate) fn describe(&self, track: TrackId, segment: usize, source: SubtitleSource) {
        let mut sources = lock(&self.sources);
        let key = (track, segment);
        if sources.contains_key(&key) {
            return;
        }
        sources.insert(key, Some(source));
        drop(sources);
        self.changed();
    }

    /// Hands out how `track` is decoded in `segment`, once.
    pub(crate) fn take_source(&self, track: TrackId, segment: usize) -> Option<SubtitleSource> {
        let mut sources = lock(&self.sources);
        sources.get_mut(&(track, segment)).and_then(Option::take)
    }

    /// Keeps the video of `segment`, which starts at `start` in the Playable.
    pub(crate) fn set_video(&self, segment: usize, start: MediaTime, video: VideoGeometry) {
        lock(&self.video).insert(segment, (start, video));
        self.changed();
    }

    /// The video of the last segment that starts at or before `time`, else of the first one.
    pub(crate) fn video_at(&self, time: MediaTime) -> Option<VideoGeometry> {
        let parts = lock(&self.video);
        let begun = parts.values().rev().find(|(start, _)| *start <= time);
        begun
            .or_else(|| parts.values().next())
            .map(|(_, video)| *video)
    }

    /// Puts into `out`, in place of what it holds, up to [`BATCH`] packets of `track` that arrived after number `after`, in
    /// the order of arrival. Returns the last number copied, else `after`.
    pub(crate) fn arrived(
        &self,
        track: TrackId,
        after: u64,
        out: &mut Vec<Arc<StoredPacket>>,
    ) -> u64 {
        out.clear();
        let packets = lock(&self.packets);
        if let Some(entries) = packets.tracks.get(&track) {
            let newer = (Bound::Excluded(after), Bound::Unbounded);
            let newer = entries.by_number.range(newer).take(BATCH);
            out.extend(
                newer.filter_map(|(&number, &start)| {
                    entries.by_start.get(&(start, number)).cloned()
                }),
            );
        }
        out.last().map_or(after, |packet| packet.number)
    }

    /// Puts into `out`, in place of what it holds, up to [`BATCH`] packets of `track` with `from <= (start, number)` and
    /// `start <= to`, in that order. Returns where to go on.
    #[cfg_attr(not(test), expect(dead_code, reason = "used from plan task 12"))]
    pub(crate) fn window(
        &self,
        track: TrackId,
        from: (MediaTime, u64),
        to: MediaTime,
        out: &mut Vec<Arc<StoredPacket>>,
    ) -> (MediaTime, u64) {
        out.clear();
        let packets = lock(&self.packets);
        if let Some(entries) = packets.tracks.get(&track) {
            let later = entries.by_start.range(from..);
            let inside = later.take_while(|((start, _), _)| *start <= to);
            out.extend(inside.take(BATCH).map(|(_, packet)| packet.clone()));
        }
        out.last()
            .map_or(from, |packet| (packet.start, packet.number + 1))
    }
}

#[cfg(test)]
mod tests {
    use koma_subs::{VideoColour, VideoMatrix};

    use super::*;
    use crate::subtitles::STORE_LIMIT;
    use crate::test_media::{H264_AAC_TS, demuxer};
    use crate::worker::tests::{wakes_me, was_woken};

    const ONE: TrackId = TrackId(1);
    const TWO: TrackId = TrackId(2);

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    fn stored(packet: Packet, millis: i64) -> StoredPacket {
        StoredPacket {
            start: ms(millis),
            shift: 0,
            duration: None,
            segment: 0,
            packet,
            number: 0,
            hash: 0,
        }
    }

    fn with(millis: i64, data: &[u8]) -> StoredPacket {
        stored(Packet::from_data(data).unwrap(), millis)
    }

    /// The starts of a track's packets in milliseconds, in order.
    fn starts(store: &SubtitleStore, track: TrackId) -> Vec<i64> {
        let (mut all, mut batch) = (Vec::new(), Vec::new());
        let mut from = (MediaTime::from_nanos(i64::MIN), 0);
        loop {
            from = store.window(track, from, MediaTime::from_nanos(i64::MAX), &mut batch);
            if batch.is_empty() {
                return all;
            }
            all.extend(batch.iter().map(|packet| packet.start.as_millis()));
        }
    }

    /// A store that holds `count` packets of 8 bytes.
    fn room(count: usize) -> SubtitleStore {
        SubtitleStore::new(count * 520)
    }

    fn small(millis: i64) -> StoredPacket {
        with(millis, &millis.to_le_bytes())
    }

    #[test]
    fn re_read_packets_are_not_stored_twice() {
        let store = SubtitleStore::new(STORE_LIMIT);
        let line = || StoredPacket {
            duration: Some(ms(500)),
            ..with(100, b"line")
        };
        assert!(store.push(ONE, line()));
        assert!(!store.push(ONE, line()));
        // Another track, and another time.
        assert!(store.push(TWO, line()));
        assert!(store.push(
            ONE,
            StoredPacket {
                start: ms(101),
                ..line()
            }
        ));
        assert_eq!(starts(&store, ONE), [100, 101]);
        assert_eq!(starts(&store, TWO), [100]);
    }

    #[test]
    fn events_at_one_time_with_other_bytes_are_kept() {
        let store = SubtitleStore::new(STORE_LIMIT);
        let line = |data, duration| StoredPacket {
            duration,
            ..with(100, data)
        };
        assert!(store.push(ONE, line(b"first", None)));
        assert!(store.push(ONE, line(b"other", None)));
        assert!(store.push(ONE, line(b"first", Some(ms(500)))));
        assert!(!store.push(ONE, line(b"other", None)));
        let mut out = Vec::new();
        assert_eq!(store.arrived(ONE, 0, &mut out), 3);
        let data: Vec<_> = out.iter().map(|packet| packet.packet.data()).collect();
        assert_eq!(data, [&b"first"[..], b"other", b"first"]);
        assert!(out.iter().map(|packet| packet.number).eq(1..=3));
        assert_eq!(out[0].hash, out[2].hash);
        assert_ne!(out[0].hash, out[1].hash);
    }

    #[test]
    fn the_farthest_packet_of_an_unselected_track_goes_first() {
        let store = room(4);
        store.watch(Some(ONE), Some((0, ms(1_000))));
        for (track, millis) in [(ONE, 9_000), (TWO, 1_200), (TWO, 400), (TWO, 1_900)] {
            assert!(store.push(track, small(millis)));
        }
        // All four fit.
        assert_eq!(starts(&store, TWO), [400, 1_200, 1_900]);
        // The farthest of the unselected one lies behind the newest, then before the playhead.
        store.push(TWO, small(1_300));
        assert_eq!(starts(&store, TWO), [400, 1_200, 1_300]);
        store.push(TWO, small(1_100));
        assert_eq!(starts(&store, TWO), [1_100, 1_200, 1_300]);
        assert_eq!(starts(&store, ONE), [9_000]);
        let mut out = Vec::new();
        assert_eq!(store.arrived(TWO, 0, &mut out), 6);
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn the_selected_track_goes_last() {
        let store = room(2);
        store.watch(Some(ONE), Some((0, ms(0))));
        store.push(ONE, small(5_000));
        store.push(ONE, small(6_000));
        // What is not selected goes at once, however near it is.
        assert!(store.push(TWO, small(0)));
        assert!(starts(&store, TWO).is_empty());
        // Only the selected one is left to take from.
        store.push(ONE, small(100));
        assert_eq!(starts(&store, ONE), [100, 5_000]);
        // With nothing selected all are alike.
        store.watch(None, Some((0, ms(5_000))));
        store.push(TWO, small(4_000));
        assert_eq!(starts(&store, ONE), [5_000]);
        assert_eq!(starts(&store, TWO), [4_000]);
        // One larger than the store does not stay.
        let store = room(2);
        store.push(ONE, small(10));
        assert!(store.push(ONE, with(0, &[0; 2_000])));
        assert!(starts(&store, ONE).is_empty());
    }

    #[test]
    fn side_data_counts_against_the_limit() {
        let mut file = demuxer(H264_AAC_TS);
        let mut packet = || {
            let mut packet = Packet::new().unwrap();
            assert!(file.read_packet(&mut packet).unwrap());
            stored(packet, 0)
        };
        let first = packet();
        let size = first.packet.size();
        assert!(size > first.packet.data().len());
        let store = SubtitleStore::new(size + 512);
        store.push(ONE, first);
        assert_eq!(starts(&store, ONE).len(), 1);
        let store = SubtitleStore::new(size + 511);
        // The same packet again, from a new file.
        let mut file = demuxer(H264_AAC_TS);
        let mut again = Packet::new().unwrap();
        file.read_packet(&mut again).unwrap();
        store.push(ONE, stored(again, 0));
        assert!(starts(&store, ONE).is_empty());
    }

    #[test]
    fn batches_are_bounded_and_resume() {
        let store = SubtitleStore::new(STORE_LIMIT);
        for n in 0..100 {
            store.push(ONE, small(n * 10));
        }
        let mut out = Vec::new();
        assert_eq!(store.arrived(ONE, 0, &mut out), 64);
        assert_eq!(out.len(), BATCH);
        assert_eq!(store.arrived(ONE, 64, &mut out), 100);
        assert_eq!(out.len(), 36);
        assert_eq!(out[0].start, ms(640));
        assert_eq!(store.arrived(ONE, 100, &mut out), 100);
        assert!(out.is_empty());
        assert_eq!(store.arrived(TWO, 7, &mut out), 7);

        let end = MediaTime::from_nanos(i64::MAX);
        let next = store.window(ONE, (ms(0), 0), end, &mut out);
        assert_eq!((out.len(), next), (64, (ms(630), 65)));
        let next = store.window(ONE, next, end, &mut out);
        assert_eq!((out.len(), next), (36, (ms(990), 101)));
        assert_eq!(out[0].start, ms(640));
        let next = store.window(ONE, next, end, &mut out);
        assert_eq!((out.len(), next), (0, (ms(990), 101)));
        // Both ends count, and the number decides within one time.
        let next = store.window(ONE, (ms(20), 3), ms(40), &mut out);
        assert_eq!((out.len(), next), (3, (ms(40), 6)));
        store.window(ONE, (ms(20), 4), ms(39), &mut out);
        assert_eq!(out.len(), 1);
        // Nothing lies after the end, and nothing in a track without packets.
        assert_eq!(
            store.window(ONE, (ms(50), 0), ms(40), &mut out),
            (ms(50), 0)
        );
        assert!(out.is_empty());
        store.window(ONE, (ms(0), 0), ms(0), &mut out);
        assert_eq!(store.window(TWO, (ms(5), 2), end, &mut out), (ms(5), 2));
        assert!(out.is_empty());
    }

    #[test]
    fn a_packet_read_again_at_another_time_replaces_the_first() {
        // At 100 ms in its file, and placed as the jumps before it were closed at that reading.
        let at = |start: i64| StoredPacket {
            shift: (start - 100) * 1_000_000,
            ..with(start, b"line")
        };
        let store = room(2);
        assert!(store.push(ONE, at(100)));
        assert!(store.push(ONE, at(30_000)));
        assert_eq!(starts(&store, ONE), [30_000]);
        assert!(!store.push(ONE, at(30_000)));
        // It arrives anew, and the one it replaced costs nothing.
        let mut out = Vec::new();
        assert_eq!(store.arrived(ONE, 1, &mut out), 2);
        store.push(ONE, small(0));
        assert_eq!(starts(&store, ONE), [0, 30_000]);
        // Another segment, or another time in the file, is another packet.
        let store = SubtitleStore::new(STORE_LIMIT);
        assert!(store.push(ONE, at(100)));
        let second = StoredPacket {
            segment: 1,
            ..at(30_000)
        };
        assert!(store.push(ONE, second));
        assert!(store.push(
            ONE,
            StoredPacket {
                shift: 0,
                ..at(101)
            }
        ));
        assert_eq!(starts(&store, ONE), [100, 101, 30_000]);
    }

    #[test]
    fn the_playhead_moves_without_the_selection() {
        let store = room(2);
        store.watch(Some(ONE), Some((0, ms(0))));
        store.push(ONE, small(0));
        store.push(ONE, small(100));
        store.set_playhead(1, ms(10_000));
        store.push(ONE, small(9_000));
        assert_eq!(starts(&store, ONE), [100, 9_000]);
        store.push(TWO, small(10_000));
        assert!(starts(&store, TWO).is_empty());
    }

    #[test]
    fn a_picture_from_before_the_last_go_does_not_move_the_playhead() {
        let store = room(2);
        store.set_playhead(2, ms(10_000));
        // The selection changes, and the playhead stays.
        store.watch(Some(ONE), Some((1, ms(0))));
        store.push(ONE, small(0));
        store.push(ONE, small(9_000));
        store.push(ONE, small(10_000));
        assert_eq!(starts(&store, ONE), [9_000, 10_000]);
        store.push(TWO, small(10_000));
        assert!(starts(&store, TWO).is_empty());
        // Without a picture it stays too.
        store.watch(Some(ONE), None);
        store.push(ONE, small(0));
        assert_eq!(starts(&store, ONE), [9_000, 10_000]);
        // From the epoch of the Go on it moves.
        for (epoch, millis) in [(2, 0), (3, 0)] {
            store.set_playhead(2, ms(10_000));
            store.watch(Some(ONE), Some((epoch, ms(millis))));
            store.push(ONE, small(100 + i64::from(epoch)));
            let held = starts(&store, ONE);
            assert!(
                held.contains(&(100 + i64::from(epoch))),
                "{epoch}: {held:?}"
            );
        }
    }

    #[test]
    fn a_source_is_handed_out_once() {
        let store = SubtitleStore::new(STORE_LIMIT);
        assert!(store.take_source(ONE, 0).is_none());
        store.describe(ONE, 0, SubtitleSource::Ass([1].into()));
        assert!(store.take_source(TWO, 0).is_none());
        assert!(store.take_source(ONE, 1).is_none());
        assert!(matches!(
            store.take_source(ONE, 0),
            Some(SubtitleSource::Ass(header)) if *header == [1]
        ));
        assert!(store.take_source(ONE, 0).is_none());
        // Described again after it left.
        store.describe(ONE, 0, SubtitleSource::Ass([2].into()));
        assert!(store.take_source(ONE, 0).is_none());
    }

    fn font(name: &str) -> Vec<Font> {
        vec![Font {
            name: name.to_owned(),
            data: [1].into(),
        }]
    }

    #[test]
    fn the_first_description_and_fonts_count() {
        let store = SubtitleStore::new(STORE_LIMIT);
        assert!(store.fonts().is_empty());
        assert!(!store.has_fonts() && !store.is_described(ONE, 0));
        store.set_fonts(font("a"));
        assert!(store.has_fonts());
        store.set_fonts(font("b"));
        assert_eq!(store.fonts(), font("a"));
        store.describe(ONE, 0, SubtitleSource::Ass([1].into()));
        store.describe(ONE, 0, SubtitleSource::Ass([2].into()));
        assert!(store.is_described(ONE, 0));
        assert!(!store.is_described(ONE, 1) && !store.is_described(TWO, 0));
        assert!(matches!(
            store.take_source(ONE, 0),
            Some(SubtitleSource::Ass(header)) if *header == [1]
        ));
        // Also after it left.
        assert!(store.is_described(ONE, 0));
    }

    fn geometry(width: u32) -> VideoGeometry {
        VideoGeometry {
            width,
            height: 1,
            sample_aspect: (1, 1),
            colour: VideoColour {
                matrix: VideoMatrix::Bt709,
                full_range: false,
            },
            frame_rate: None,
        }
    }

    #[test]
    fn the_geometry_of_the_part_at_a_time_is_given() {
        let store = SubtitleStore::new(STORE_LIMIT);
        let at = |millis| store.video_at(ms(millis)).map(|video| video.width);
        assert_eq!(at(0), None);
        store.set_video(1, ms(1_000), geometry(2));
        store.set_video(2, ms(2_000), geometry(3));
        // Before the first one that is known, that one.
        assert_eq!(at(0), Some(2));
        store.set_video(0, ms(0), geometry(1));
        for (millis, width) in [
            (-1, 1),
            (0, 1),
            (999, 1),
            (1_000, 2),
            (1_999, 2),
            (2_000, 3),
        ] {
            assert_eq!(at(millis), Some(width), "{millis}");
        }
    }

    #[test]
    fn a_later_geometry_of_a_part_replaces_the_first() {
        let store = SubtitleStore::new(STORE_LIMIT);
        store.set_video(0, ms(0), geometry(1));
        store.set_video(0, ms(0), geometry(2));
        assert_eq!(store.video_at(ms(5)), Some(geometry(2)));
    }

    #[test]
    fn every_change_wakes_the_reader() {
        let store = SubtitleStore::new(STORE_LIMIT);
        store.set_wake(wakes_me());
        store.push(ONE, small(0));
        assert!(was_woken());
        store.set_fonts(Vec::new());
        assert!(was_woken());
        store.describe(ONE, 0, SubtitleSource::Ass([1].into()));
        assert!(was_woken());
        store.set_video(0, ms(0), geometry(1));
        assert!(was_woken());
        // What changes nothing, and what the reader does itself, does not.
        store.push(ONE, small(0));
        store.set_fonts(Vec::new());
        store.describe(ONE, 0, SubtitleSource::Ass([1].into()));
        store.watch(Some(ONE), Some((0, ms(0))));
        store.take_source(ONE, 0);
        assert!(!was_woken());
    }
}
