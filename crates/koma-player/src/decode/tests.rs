use std::num::NonZeroU32;

use koma_core::SourceError;

use super::*;
use crate::test_media::{H264_AAC_MP4, demuxer};
use crate::worker::Wake;

#[test]
fn sound_comes_through_to_its_last_frame() {
    let mut file = demuxer(H264_AAC_MP4);
    file.set_active_streams(&[1]);
    let queue = Arc::new(PacketQueue::new(Wake::default(), Wake::default()));
    queue.push_item(Item::Part(Box::new(Part {
        decoder: AudioDecoder::open(&file, 1).unwrap(),
        shift: 5_000_000_000,
        start: MediaTime::ZERO,
        end: None,
        sample_aspect: (1, 1),
    })));
    let mut packet = Packet::new().unwrap();
    let mut sent = Vec::new();
    while file.read_packet(&mut packet).unwrap() {
        sent.extend(packet.pts().map(|pts| plus(pts, 5_000_000_000)));
        queue.push(&mut packet, MediaTime::ZERO).unwrap();
    }
    // The encoder's lead-in comes before the sound begins, and the decoder cuts it off.
    assert!(sent.remove(0) < plus(MediaTime::ZERO, 5_000_000_000));
    let until = MediaTime::from_millis(7_000).unwrap();
    queue.push_item(Item::End { until });

    let mut decoding = Decoding::new(queue).unwrap();
    let mut frame = AudioFrame::new().unwrap();
    let mut times = Vec::new();
    let mut last = Decoded::Nothing;
    // Each packet takes two steps at most, and a few more open and close the part.
    for _ in 0..2 * sent.len() + 10 {
        last = decoding.next(&mut frame);
        if let Decoded::Frame(place) = last {
            times.extend(frame.pts().map(|pts| place.time(pts)));
        }
        if matches!(last, Decoded::End(_)) {
            break;
        }
    }
    assert_eq!(last, Decoded::End(until));
    assert_eq!(times, sent);
    assert_eq!(decoding.next(&mut frame), Decoded::Dry);
}

/// Packets of sound, this many milliseconds apart; `false` for one that does not decode.
fn fill(queue: &PacketQueue<AudioDecoder>, good: &[bool], apart: usize) {
    let mut file = demuxer(H264_AAC_MP4);
    file.set_active_streams(&[1]);
    queue.push_item(Item::Part(Box::new(Part {
        decoder: AudioDecoder::open(&file, 1).unwrap(),
        shift: 0,
        start: MediaTime::ZERO,
        end: None,
        sample_aspect: (1, 1),
    })));
    let at = |n: usize| i64::try_from(n * apart).unwrap() * 1_000_000;
    let (mut sound, mut other) = (Packet::new().unwrap(), Packet::new().unwrap());
    for (n, good) in good.iter().enumerate() {
        // A picture is no sound.
        file.set_active_streams(&[usize::from(*good)]);
        file.seek(MediaTime::ZERO).unwrap();
        let packet = if *good { &mut sound } else { &mut other };
        assert!(file.read_packet(packet).unwrap());
        let now = packet.dts().unwrap().as_nanos();
        packet.shift(MediaTime::from_nanos(at(n) - now));
        queue.push(packet, MediaTime::ZERO).unwrap();
    }
}

/// Why the track is given up, if it is.
fn broken(queue: &Arc<PacketQueue<AudioDecoder>>) -> Option<PlaybackError> {
    let mut decoding = Decoding::new(queue.clone()).unwrap();
    let mut frame = AudioFrame::new().unwrap();
    for _ in 0..10_000 {
        match decoding.next(&mut frame) {
            Decoded::Broken(error) => return Some(error),
            Decoded::Dry => return None,
            _ => {}
        }
    }
    panic!("no end");
}

#[test]
fn a_track_is_broken_after_fifty_failures_and_thirty_seconds() {
    let queue = || Arc::new(PacketQueue::new(Wake::default(), Wake::default()));
    for (apart, enough) in [(1_000, 50), (600, 51), (100, 301)] {
        for (count, expected) in [
            (enough - 1, None),
            (enough, Some(PlaybackError::InvalidData)),
        ] {
            let queue = queue();
            fill(&queue, &vec![false; count], apart);
            assert_eq!(broken(&queue), expected, "{apart} {count}");
            // The demux thread need not wait for the queue of a broken track.
            assert_eq!(queue.load().is_none(), expected.is_some());
        }
    }
    // Sound in the middle, and the next part, begin anew.
    let mut good = vec![false; 99];
    good[49] = true;
    let parts = queue();
    fill(&parts, &good, 1_000);
    fill(&parts, &[false; 49], 1_000);
    assert_eq!(broken(&parts), None);
}

#[test]
fn failures_among_the_last_frames_do_not_stop_the_next_part() {
    let queue = Arc::new(PacketQueue::new(Wake::default(), Wake::default()));
    for good in [false, true] {
        let mut file = demuxer(H264_AAC_MP4);
        file.set_active_streams(&[usize::from(!good)]);
        // With four threads the decoder tells of the last failures only when it is asked for its last frames.
        let threads = NonZeroU32::new(4);
        queue.push_item(Item::Part(Box::new(Part {
            decoder: VideoDecoder::open(&file, 0, threads).unwrap(),
            shift: 0,
            start: MediaTime::ZERO,
            end: None,
            sample_aspect: (1, 1),
        })));
        let mut packet = Packet::new().unwrap();
        while file.read_packet(&mut packet).unwrap() {
            queue.push(&mut packet, MediaTime::ZERO).unwrap();
        }
    }
    let until = MediaTime::ZERO;
    queue.push_item(Item::End { until });
    let mut decoding = Decoding::new(queue).unwrap();
    let mut frame = VideoFrame::new().unwrap();
    let mut pictures = 0;
    for _ in 0..1_000 {
        match decoding.next(&mut frame) {
            Decoded::Frame(_) => pictures += 1,
            Decoded::Nothing => {}
            last => {
                assert_eq!((last, pictures), (Decoded::End(until), 50));
                return;
            }
        }
    }
    panic!("no end");
}

#[test]
fn errors_keep_what_the_viewer_can_act_on() {
    let cases = [
        (
            FfmpegError::Source(SourceError::Unavailable),
            PlaybackError::Source(SourceError::Unavailable),
        ),
        (FfmpegError::InvalidData, PlaybackError::InvalidData),
        (
            FfmpegError::UnsupportedCodec,
            PlaybackError::UnsupportedCodec,
        ),
        (FfmpegError::TooManyStreams, PlaybackError::LimitExceeded),
        (FfmpegError::TooManyChapters, PlaybackError::LimitExceeded),
        (FfmpegError::OutOfMemory, PlaybackError::Failed),
    ];
    for (error, expected) in cases {
        assert_eq!(playback_error(error), expected);
    }
}

#[test]
fn skip_non_ref_applies_to_active_and_subsequent_parts_and_reduces_decoded_frames() {
    let decode_count = |skip_before_part: bool| {
        let mut file = demuxer(H264_AAC_MP4);
        file.set_active_streams(&[0]);
        let queue = Arc::new(PacketQueue::new(Wake::default(), Wake::default()));
        queue.push_item(Item::Part(Box::new(Part {
            decoder: VideoDecoder::open(&file, 0, NonZeroU32::new(1)).unwrap(),
            shift: 0,
            start: MediaTime::ZERO,
            end: None,
            sample_aspect: (1, 1),
        })));
        let mut packet = Packet::new().unwrap();
        while file.read_packet(&mut packet).unwrap() {
            queue.push(&mut packet, MediaTime::ZERO).unwrap();
        }
        queue.push_item(Item::End {
            until: MediaTime::ZERO,
        });

        let mut decoding = Decoding::new(queue).unwrap();
        if skip_before_part {
            decoding.set_skip_non_ref(true);
        }
        let mut frame = VideoFrame::new().unwrap();
        let mut count = 0;
        for _ in 0..500 {
            match decoding.next(&mut frame) {
                Decoded::Frame(place) => {
                    assert_eq!(place.sample_aspect, (1, 1));
                    count += 1;
                }
                Decoded::End(_) => {
                    assert!(decoding.last_packet_time().is_some());
                    return count;
                }
                _ => {}
            }
        }
        panic!("no end");
    };

    let full = decode_count(false);
    let skipped = decode_count(true);
    assert_eq!(full, 50);
    assert!(
        skipped < full,
        "skip_non_ref should drop non-reference B-frames ({skipped} vs {full})"
    );
}

#[test]
fn last_packet_time_is_none_until_a_packet_is_sent_and_uses_playable_time() {
    let mut file = demuxer(H264_AAC_MP4);
    file.set_active_streams(&[0]);
    let queue = Arc::new(PacketQueue::new(Wake::default(), Wake::default()));
    let mut decoding = Decoding::new(queue.clone()).unwrap();
    assert_eq!(decoding.last_packet_time(), None);

    let shift = 5_000_000_000;
    queue.push_item(Item::Part(Box::new(Part {
        decoder: VideoDecoder::open(&file, 0, NonZeroU32::new(1)).unwrap(),
        shift,
        start: MediaTime::ZERO,
        end: None,
        sample_aspect: (1, 1),
    })));
    let mut packet = Packet::new().unwrap();
    assert!(file.read_packet(&mut packet).unwrap());
    let stamp = packet.pts().or(packet.dts()).expect("packet time");
    queue.push(&mut packet, MediaTime::ZERO).unwrap();

    let mut frame = VideoFrame::new().unwrap();
    for _ in 0..4 {
        if decoding.last_packet_time().is_some() {
            break;
        }
        let _ = decoding.next(&mut frame);
    }
    assert_eq!(decoding.last_packet_time(), Some(plus(stamp, shift)));
}
