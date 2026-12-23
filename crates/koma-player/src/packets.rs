//! The packets between the demux thread and one decoder thread.

use std::collections::VecDeque;
use std::mem;
use std::sync::Mutex;
use std::time::Duration;

use koma_core::MediaTime;
use koma_ffmpeg::{FfmpegError, Packet};

use crate::worker::{Wake, lock};

/// What a decoder needs to know about the packets that follow: they come from one segment. Times are Playable time.
pub(crate) struct Part<D> {
    /// Decodes the packets.
    pub(crate) decoder: D,
    /// Nanoseconds to add to a time in the file to get the Playable time.
    pub(crate) shift: i64,
    /// Where the segment starts.
    pub(crate) start: MediaTime,
    /// Where the segment ends, unless it plays to the end of its data.
    pub(crate) end: Option<MediaTime>,
    /// Sample aspect ratio `(num, den)` of a video part, `(0, 1)` when the stream does not say; audio parts carry `(1, 1)`.
    pub(crate) sample_aspect: (u32, u32),
}

/// What a decoder finds in its queue.
pub(crate) enum Item<D> {
    /// The packets that follow belong to another part.
    Part(Box<Part<D>>),
    /// A packet; it has been handed over.
    Packet,
    /// The file has no sound up to this time.
    Quiet {
        /// Playable time.
        until: MediaTime,
    },
    /// Nothing follows.
    End {
        /// The end of the data of all streams, in Playable time.
        until: MediaTime,
    },
}

/// How much waits in a queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Load {
    /// The number of packets.
    pub(crate) packets: usize,
    /// Their data, and [`OVERHEAD`] for each.
    pub(crate) bytes: usize,
    /// From the first packet to the last.
    pub(crate) length: Duration,
}

/// What a packet counts beside its data, so that a file of tiny packets is bounded too.
const OVERHEAD: usize = 512;

/// Packets and [`Item`]s in order, shared by the demux thread and one decoder thread. The packets travel by swapping, so none is made
/// once enough are in use.
pub(crate) struct PacketQueue<D> {
    state: Mutex<State<D>>,
    producer: Wake,
    consumer: Wake,
}

struct State<D> {
    waiting: VecDeque<Entry<D>>,
    /// Empty packets for the next pushes.
    spare: Vec<Packet>,
    packets: usize,
    bytes: usize,
    /// The time of the last packet pushed.
    last: MediaTime,
    /// Nobody takes anything any longer.
    closed: bool,
}

enum Entry<D> {
    Packet(Packet, MediaTime),
    Item(Item<D>),
}

impl<D> PacketQueue<D> {
    /// An empty queue that wakes the thread on the other side.
    pub(crate) fn new(producer: Wake, consumer: Wake) -> Self {
        let state = State {
            waiting: VecDeque::new(),
            spare: Vec::new(),
            packets: 0,
            bytes: 0,
            last: MediaTime::ZERO,
            closed: false,
        };
        Self {
            state: Mutex::new(state),
            producer,
            consumer,
        }
    }

    /// Takes the packet and leaves an empty one. `time` is its Playable time, or the last one known. After [`close`](Self::close) it stays with the
    /// caller.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when no packet can be made.
    pub(crate) fn push(&self, packet: &mut Packet, time: MediaTime) -> Result<(), FfmpegError> {
        let mut state = lock(&self.state);
        if state.closed {
            return Ok(());
        }
        let spare = state.spare.pop().map_or_else(Packet::new, Ok);
        spare.map(|spare| {
            let packet = mem::replace(packet, spare);
            state.packets += 1;
            state.bytes += cost(&packet);
            state.last = time;
            state.waiting.push_back(Entry::Packet(packet, time));
            drop(state);
            self.consumer.notify();
        })
    }

    /// Adds anything but a packet.
    pub(crate) fn push_item(&self, item: Item<D>) {
        let mut state = lock(&self.state);
        if !state.closed {
            state.waiting.push_back(Entry::Item(item));
        }
        drop(state);
        self.consumer.notify();
    }

    /// The next item. With [`Item::Packet`] its data is in `packet`, which is empty otherwise.
    pub(crate) fn pop(&self, packet: &mut Packet) -> Option<Item<D>> {
        // Outside the lock, because it frees memory.
        packet.clear();
        let item = {
            let mut state = lock(&self.state);
            match state.waiting.pop_front()? {
                Entry::Packet(next, _) => {
                    state.packets -= 1;
                    state.bytes -= cost(&next);
                    state.spare.push(mem::replace(packet, next));
                    Item::Packet
                }
                Entry::Item(item) => item,
            }
        };
        self.producer.notify();
        Some(item)
    }

    /// Nobody takes anything any longer, because the track is broken.
    pub(crate) fn close(&self) {
        let mut state = lock(&self.state);
        state.closed = true;
        let waiting = mem::take(&mut state.waiting);
        drop(state);
        drop(waiting);
        self.producer.notify();
    }

    /// How much waits; `None` when nobody takes it any longer.
    pub(crate) fn load(&self) -> Option<Load> {
        let state = lock(&self.state);
        let first = state.waiting.iter().find_map(|entry| match entry {
            Entry::Packet(_, time) => Some(*time),
            Entry::Item(_) => None,
        });
        let length = first.map_or(0, |first| {
            state.last.as_nanos().saturating_sub(first.as_nanos())
        });
        let load = Load {
            packets: state.packets,
            bytes: state.bytes,
            length: Duration::from_nanos(u64::try_from(length).unwrap_or(0)),
        };
        Some(load).filter(|_| !state.closed)
    }
}

fn cost(packet: &Packet) -> usize {
    packet.size().saturating_add(OVERHEAD)
}

#[cfg(test)]
mod tests {
    use koma_ffmpeg::Demuxer;

    use super::*;
    use crate::test_media::{H264_AAC_MP4, demuxer};
    use crate::worker::tests::{wakes_me, was_woken};

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// A queue whose decoders are names.
    fn queue() -> PacketQueue<&'static str> {
        PacketQueue::new(Wake::default(), Wake::default())
    }

    fn part(name: &'static str) -> Item<&'static str> {
        Item::Part(Box::new(Part {
            decoder: name,
            shift: -5,
            start: ms(1),
            end: Some(ms(2)),
            sample_aspect: (1, 1),
        }))
    }

    /// Reads the next packet of the file and pushes it; returns its data and its size in memory.
    fn feed(queue: &PacketQueue<&'static str>, file: &mut Demuxer, time: i64) -> (Vec<u8>, usize) {
        let mut packet = Packet::new().unwrap();
        assert!(file.read_packet(&mut packet).unwrap());
        let (data, size) = (packet.data().to_vec(), packet.size());
        assert!(!data.is_empty());
        queue.push(&mut packet, ms(time)).unwrap();
        assert!(packet.data().is_empty());
        (data, size)
    }

    #[test]
    fn parts_packets_and_the_end_keep_their_order() {
        let (queue, mut file) = (queue(), demuxer(H264_AAC_MP4));
        queue.push_item(part("first"));
        let packets = [feed(&queue, &mut file, 0), feed(&queue, &mut file, 20)];
        queue.push_item(part("second"));
        let (last, _) = feed(&queue, &mut file, 40);
        queue.push_item(Item::Quiet { until: ms(60) });
        queue.push_item(Item::End { until: ms(80) });

        let mut packet = Packet::new().unwrap();
        let mut next = || match queue.pop(&mut packet) {
            Some(Item::Part(part)) => {
                assert_eq!((part.shift, part.start, part.end), (-5, ms(1), Some(ms(2))));
                part.decoder.as_bytes().to_vec()
            }
            Some(Item::Packet) => packet.data().to_vec(),
            Some(Item::Quiet { until }) => format!("quiet {}", until.as_millis()).into_bytes(),
            Some(Item::End { until }) => format!("end {}", until.as_millis()).into_bytes(),
            None => b"nothing".to_vec(),
        };
        assert_eq!(next(), b"first");
        assert_eq!(next(), packets[0].0);
        assert_eq!(next(), packets[1].0);
        assert_eq!(next(), b"second");
        assert_eq!(next(), last);
        assert_eq!(next(), b"quiet 60");
        assert_eq!(next(), b"end 80");
        assert_eq!(next(), b"nothing");
    }

    #[test]
    fn the_load_follows_each_step() {
        let (queue, mut file) = (queue(), demuxer(H264_AAC_MP4));
        let expect = |packets: &[usize], millis| {
            let load = Load {
                packets: packets.len(),
                bytes: packets.iter().map(|size| size + 512).sum(),
                length: Duration::from_millis(millis),
            };
            assert_eq!(queue.load(), Some(load));
        };
        expect(&[], 0);
        queue.push_item(part("no load"));
        expect(&[], 0);
        let mut sizes = Vec::new();
        // The last time steps back, as at a fault in the file.
        for (time, length) in [(1_000, 0), (1_040, 40), (1_100, 100), (500, 0)] {
            sizes.push(feed(&queue, &mut file, time).1);
            expect(&sizes, length);
        }
        let mut packet = Packet::new().unwrap();
        queue.pop(&mut packet);
        expect(&sizes, 0);
        queue.pop(&mut packet);
        expect(&sizes[1..], 0);
        sizes.push(feed(&queue, &mut file, 1_240).1);
        expect(&sizes[1..], 200);
        while queue.pop(&mut packet).is_some() {}
        expect(&[], 0);
    }

    #[test]
    fn a_closed_queue_takes_nothing() {
        let mut file = demuxer(H264_AAC_MP4);
        let wake = wakes_me();
        let queue = PacketQueue::new(wake.clone(), Wake::default());
        queue.push_item(part("first"));
        feed(&queue, &mut file, 0);
        queue.close();
        assert!(was_woken(&wake));
        assert_eq!(queue.load(), None);
        let mut packet = Packet::new().unwrap();
        assert!(file.read_packet(&mut packet).unwrap());
        queue.push(&mut packet, ms(0)).unwrap();
        assert!(!packet.data().is_empty());
        queue.push_item(part("second"));
        assert!(queue.pop(&mut packet).is_none());
    }

    #[test]
    fn packets_are_used_again_and_hold_nothing_meanwhile() {
        let (queue, mut file) = (queue(), demuxer(H264_AAC_MP4));
        let mut packet = Packet::new().unwrap();
        for _ in 0..10 {
            for at in 0..3 {
                feed(&queue, &mut file, at);
            }
            for _ in 0..3 {
                queue.pop(&mut packet);
                assert!(!packet.data().is_empty());
            }
            assert!(queue.pop(&mut packet).is_none());
            assert!(packet.data().is_empty());
        }
        let state = lock(&queue.state);
        assert_eq!(state.spare.len(), 3);
        assert!(state.spare.iter().all(|packet| packet.data().is_empty()));
    }

    #[test]
    fn a_push_wakes_the_decoder_and_a_pop_the_demux_thread() {
        let mut file = demuxer(H264_AAC_MP4);
        let wake = wakes_me();
        let to_decoder = PacketQueue::new(Wake::default(), wake.clone());
        feed(&to_decoder, &mut file, 0);
        assert!(was_woken(&wake));
        to_decoder.push_item(Item::End { until: ms(0) });
        assert!(was_woken(&wake));

        let wake = wakes_me();
        let to_demux = PacketQueue::new(wake.clone(), Wake::default());
        feed(&to_demux, &mut file, 0);
        to_demux.pop(&mut Packet::new().unwrap());
        assert!(was_woken(&wake));
    }
}
