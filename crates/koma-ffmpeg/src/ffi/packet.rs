//! A packet: one `AVPacket`, allocated once and refilled by `Demuxer::read_packet`, or made from bytes by
//! `Packet::from_data`.

use std::ptr::{self, NonNull};
use std::{mem, slice};

use ffmpeg_sys_next as sys;
use koma_core::{MediaTime, TimeBase};

use crate::FfmpegError;
use crate::demux::packet_size;
use crate::error::check;
use crate::formats::has_flag;
use crate::guard::non_null;
use crate::live;
use crate::time::{media_duration, media_time};

/// One compressed packet of a stream, filled by [`Demuxer::read_packet`](crate::Demuxer::read_packet) or made from
/// bytes by [`Packet::from_data`]. A packet for reading is allocated once and reused: each read releases what it held
/// before, so reading allocates nothing in Koma's code. A read packet's times are in the file's time.
///
/// A `Packet` can move to another thread (the decode thread) and be read from several at once; changing it needs
/// `&mut`.
pub struct Packet {
    packet: NonNull<sys::AVPacket>,
    /// The time base of the packet's stream, set by `read_packet`: `av_read_frame` leaves `AVPacket.time_base`
    /// unset.
    time_base: Option<TimeBase>,
}

// SAFETY: a `Packet` owns its `AVPacket`, and nothing else holds the pointer. The bytes it refers to are
// reference-counted (`av_read_frame` makes every packet it returns reference-counted: `ff_read_packet` and
// `parse_packet` in `libavformat/demux.c`, FFmpeg 9.1; `av_new_packet` in `from_data` does too), the counts are atomic
// and nobody writes shared bytes, so the packet can be read and released on another thread while the demuxer reads on.
unsafe impl Send for Packet {}

// SAFETY: every `&self` method only reads the packet, and every change needs `&mut self`. The calls given `as_ptr`
// (`avcodec_send_packet` and `avcodec_decode_subtitle2`, which take a `const AVPacket *`) only read it too;
// `avcodec_send_packet` takes its own atomically counted reference.
unsafe impl Sync for Packet {}

impl Packet {
    /// An empty packet, for [`Demuxer::read_packet`](crate::Demuxer::read_packet) to fill.
    ///
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when the allocation fails.
    pub fn new() -> Result<Packet, FfmpegError> {
        // SAFETY: the function takes no arguments and returns a blank packet or null.
        non_null(unsafe { sys::av_packet_alloc() }).map(|packet| {
            live::opened();
            Packet {
                packet,
                time_base: None,
            }
        })
    }

    /// A packet holding a copy of `data`, without times.
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when `data` is too long for FFmpeg (a C `int`, less its padding);
    /// [`FfmpegError::OutOfMemory`] when an allocation fails.
    pub fn from_data(data: &[u8]) -> Result<Packet, FfmpegError> {
        packet_size(data.len()).and_then(|size| {
            Packet::new().and_then(|mut packet| {
                // SAFETY: the packet is live, blank and this is its only use.
                check(unsafe { sys::av_new_packet(packet.as_mut_ptr(), size) }).map(|_| {
                    // SAFETY: `av_new_packet` gave the packet a buffer of its own of `size`, that is `data.len()`,
                    // bytes, which cannot overlap `data`.
                    unsafe {
                        ptr::copy_nonoverlapping(data.as_ptr(), packet.raw().data, data.len());
                    }
                    packet
                })
            })
        })
    }

    /// The index of the packet's stream in [`MediaInfo::streams`](crate::MediaInfo::streams); 0 for a packet no
    /// demuxer filled.
    #[must_use]
    pub fn stream_index(&self) -> usize {
        // FFmpeg never returns a negative index (`handle_new_packet` in `libavformat/demux.c` asserts it is below the
        // stream count); the fallback names no stream.
        usize::try_from(self.raw().stream_index).unwrap_or(usize::MAX)
    }

    /// The presentation time, or `None` when the file gives none.
    #[must_use]
    pub fn pts(&self) -> Option<MediaTime> {
        media_time(self.raw().pts, self.time_base)
    }

    /// The decoding time, or `None` when the file gives none (Matroska stores only presentation times).
    #[must_use]
    pub fn dts(&self) -> Option<MediaTime> {
        media_time(self.raw().dts, self.time_base)
    }

    /// How long the packet lasts, or `None` when that is unknown.
    #[must_use]
    pub fn duration(&self) -> Option<MediaTime> {
        media_duration(self.raw().duration, self.time_base)
    }

    /// Whether the packet is a keyframe (`AV_PKT_FLAG_KEY`), where decoding can start.
    #[must_use]
    pub fn is_keyframe(&self) -> bool {
        has_flag(self.raw().flags, sys::AV_PKT_FLAG_KEY)
    }

    /// The packet's bytes; empty for an empty packet.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        let packet = self.raw();
        NonNull::new(packet.data)
            .zip(usize::try_from(packet.size).ok())
            .map(|(data, size)| {
                // SAFETY: a packet's `data` holds `size` bytes until the packet is released, which needs `&mut self`.
                unsafe { slice::from_raw_parts(data.as_ptr(), size) }
            })
            .unwrap_or_default()
    }

    /// Releases what the packet holds, so a packet kept for later reads takes no memory beyond itself.
    pub fn clear(&mut self) {
        // SAFETY: the packet is live and `&mut self` makes this its only use; `av_packet_unref` releases its data and leaves it
        // blank.
        unsafe { sys::av_packet_unref(self.as_mut_ptr()) };
        self.time_base = None;
    }

    /// The bytes the packet keeps in memory: its data and its side data, which a file can make much larger than the data.
    #[must_use]
    pub fn size(&self) -> usize {
        let packet = self.raw();
        let count = usize::try_from(packet.side_data_elems).unwrap_or(0);
        let side = (0..count).map(|index| {
            // SAFETY: `side_data` holds `side_data_elems` entries until the packet is released, which needs `&mut self`. Only the size is
            // read, not the type, which is a C value in a Rust enum.
            unsafe { ptr::addr_of!((*packet.side_data.add(index)).size).read() }
        });
        side.fold(self.data().len(), usize::saturating_add)
    }

    /// The bytes of the buffer behind the data, which can be far larger than the data: a demuxer can read into a
    /// buffer of a fixed size, or give several packets parts of one. 0 without a buffer.
    #[must_use]
    pub fn buffer_size(&self) -> usize {
        NonNull::new(self.raw().buf).map_or(0, |buffer| {
            // SAFETY: the packet holds a reference to its buffer until it is released, which needs `&mut self`; the
            // size of a reference does not change meanwhile.
            unsafe { buffer.as_ref() }.size
        })
    }

    /// Gives the packet a buffer of its own that holds its data plus FFmpeg's padding, for a packet that is kept for
    /// a long time. The data, times, flags, stream index and side data stay.
    ///
    /// # Errors
    /// [`FfmpegError::Ffmpeg`] with `AVERROR(EINVAL)` when the data is too long for FFmpeg (a C `int`, less its
    /// padding); [`FfmpegError::OutOfMemory`] when an allocation fails. The packet then stays as it was.
    pub fn own_data(&mut self) -> Result<(), FfmpegError> {
        Packet::from_data(self.data()).and_then(|mut own| {
            // SAFETY: both packets are live and they are two, so the call writes `own` alone and only reads `self`.
            // `own` holds nothing but its data, so no side data is overwritten.
            check(unsafe { sys::av_packet_copy_props(own.as_mut_ptr(), self.as_ptr()) }).map(|_| {
                own.time_base = self.time_base;
                mem::swap(self, &mut own);
            })
        })
    }

    /// Moves the packet's times by `by`, rounded to the unit of its stream, so that its decoder gives frames with the new times.
    pub fn shift(&mut self, by: MediaTime) {
        let ticks = self
            .time_base
            .and_then(|base| by.to_ticks(base))
            .unwrap_or(0);
        // SAFETY: the packet is live and `&mut self` makes this its only use.
        let packet = unsafe { self.packet.as_mut() };
        for time in [&mut packet.pts, &mut packet.dts] {
            if *time != sys::AV_NOPTS_VALUE {
                *time = time.saturating_add(ticks);
            }
        }
    }

    /// The packet, for `avcodec_send_packet` and `avcodec_decode_subtitle2`.
    pub(crate) fn as_ptr(&self) -> *const sys::AVPacket {
        self.packet.as_ptr()
    }

    /// The packet, for the calls in which FFmpeg writes it (`av_read_frame`, `av_new_packet`, `av_packet_unref`).
    pub(crate) fn as_mut_ptr(&mut self) -> *mut sys::AVPacket {
        self.packet.as_ptr()
    }

    /// Records the time base of the packet's stream.
    pub(crate) fn set_time_base(&mut self, time_base: Option<TimeBase>) {
        self.time_base = time_base;
    }

    /// The packet's fields.
    fn raw(&self) -> &sys::AVPacket {
        // SAFETY: the packet is live while `self` is; FFmpeg writes it only in calls given `as_mut_ptr`, which takes
        // `&mut self`.
        unsafe { self.packet.as_ref() }
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        let mut packet = self.packet.as_ptr();
        // SAFETY: the packet came from `av_packet_alloc` and nothing else holds it; `av_packet_free` releases its data,
        // then frees it.
        unsafe { sys::av_packet_free(&raw mut packet) };
        live::closed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Demuxer;
    use crate::test_media::{H264_AAC_MP4, H264_AAC_TS, memory};

    #[test]
    fn a_cleared_packet_is_empty_and_can_be_filled_again() {
        let (source, interrupt) = memory(H264_AAC_MP4);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        let mut packet = Packet::new().unwrap();
        demuxer.read_packet(&mut packet).unwrap();
        assert!(!packet.data().is_empty() && packet.is_keyframe());
        packet.clear();
        assert!(packet.data().is_empty() && !packet.is_keyframe());
        assert_eq!((packet.pts(), packet.time_base), (None, None));
        demuxer.read_packet(&mut packet).unwrap();
        assert!(!packet.data().is_empty());
    }

    #[test]
    fn shifted_times_keep_their_distance() {
        let (source, interrupt) = memory(H264_AAC_MP4);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        let mut packet = Packet::new().unwrap();
        demuxer.read_packet(&mut packet).unwrap();
        let (pts, dts) = (packet.pts().unwrap(), packet.dts().unwrap());
        assert_ne!(pts, dts);
        for hours in [1, -2] {
            let by = hours * 3_600_000_000_000;
            packet.shift(MediaTime::from_nanos(by));
            let later = |time: MediaTime| Some(MediaTime::from_nanos(time.as_nanos() + by));
            assert_eq!((packet.pts(), packet.dts()), (later(pts), later(dts)));
            packet.shift(MediaTime::from_nanos(-by));
        }
        // What has no time gets none.
        packet.clear();
        packet.shift(MediaTime::from_nanos(1_000_000_000));
        assert_eq!(
            (packet.pts(), packet.raw().pts),
            (None, sys::AV_NOPTS_VALUE)
        );
        packet.set_time_base(koma_core::TimeBase::new(1, 1_000));
        packet.shift(MediaTime::from_nanos(1_000_000_000));
        assert_eq!((packet.pts(), packet.dts()), (None, None));
    }

    #[test]
    fn side_data_counts_in_the_size() {
        let mut packet = Packet::new().unwrap();
        assert_eq!(packet.size(), 0);
        // SAFETY: the packet is live and nothing else uses it; each call allocates a buffer that the packet owns, or gives null.
        unsafe {
            assert_eq!(sys::av_new_packet(packet.as_mut_ptr(), 100), 0);
            for (kind, size) in [
                (sys::AVPacketSideDataType::AV_PKT_DATA_NEW_EXTRADATA, 5_000),
                (
                    sys::AVPacketSideDataType::AV_PKT_DATA_MATROSKA_BLOCKADDITIONAL,
                    70_000,
                ),
            ] {
                let data = sys::av_packet_new_side_data(packet.as_mut_ptr(), kind, size);
                assert!(!data.is_null());
            }
        }
        assert_eq!((packet.data().len(), packet.size()), (100, 75_100));
        packet.clear();
        assert_eq!(packet.size(), 0);
    }

    #[test]
    fn a_packet_can_be_given_a_buffer_no_larger_than_its_data() {
        let (source, interrupt) = memory(H264_AAC_TS);
        let mut demuxer = Demuxer::open(source, interrupt).unwrap();
        let mut packet = Packet::new().unwrap();
        // MPEG-TS reads into buffers far larger than what some packets hold.
        loop {
            assert!(demuxer.read_packet(&mut packet).unwrap(), "no such packet");
            if packet.stream_index() == 1 && packet.buffer_size() > packet.data().len() + 512 {
                break;
            }
        }
        let fields = |packet: &Packet| {
            let times = (packet.pts(), packet.dts(), packet.duration());
            let flags = (packet.is_keyframe(), packet.stream_index());
            // The size counts the side data, which MPEG-TS adds.
            (packet.data().to_vec(), packet.size(), times, flags)
        };
        let before = fields(&packet);
        assert!(before.1 > before.0.len() && before.2.0.is_some());
        packet.own_data().unwrap();
        assert_eq!(fields(&packet), before);
        // FFmpeg pads every buffer with 64 zero bytes (`AV_INPUT_BUFFER_PADDING_SIZE`).
        assert_eq!(packet.buffer_size(), before.0.len() + 64);
    }

    #[test]
    fn an_empty_packet_holds_nothing() {
        let packet = Packet::new().unwrap();
        assert_eq!(packet.stream_index(), 0);
        assert_eq!(
            (packet.pts(), packet.dts(), packet.duration()),
            (None, None, None)
        );
        assert!(!packet.is_keyframe());
        assert!(packet.data().is_empty());
        assert_eq!(packet.buffer_size(), 0);
        let mut packet = Packet::from_data(&[1, 2, 3]).unwrap();
        assert_eq!(packet.buffer_size(), 67);
        packet.own_data().unwrap();
        assert_eq!((packet.data(), packet.pts()), (&[1, 2, 3][..], None));
    }

    #[test]
    fn packets_are_freed() {
        let start = live::count();
        let packet = Packet::new().unwrap();
        assert_eq!(live::count(), start + 1);
        drop(packet);
        assert_eq!(live::count(), start);
    }

    #[test]
    fn a_packet_from_bytes_holds_a_copy() {
        let mut bytes = vec![1, 2, 3];
        let packet = Packet::from_data(&bytes).unwrap();
        bytes[0] = 9;
        assert_eq!(packet.data(), [1, 2, 3]);
        assert_eq!(
            (packet.pts(), packet.dts(), packet.duration()),
            (None, None, None)
        );
        assert!(Packet::from_data(&[]).unwrap().data().is_empty());
    }

    #[test]
    fn packets_are_shared_between_threads() {
        fn shared<T: Sync>() {}
        shared::<Packet>();
    }

    #[test]
    fn packet_is_send() {
        let packet = Packet::new().unwrap();
        let empty = std::thread::spawn(move || packet.data().is_empty())
            .join()
            .unwrap();
        assert!(empty);
    }
}
