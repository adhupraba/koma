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
