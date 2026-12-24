//! The generated test clips of `koma-ffmpeg` (docs/testing/sample-media.md), opened from memory.

use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Instant;

use koma_audio::device::{DeviceInfo, Ended, StreamPlan};
use koma_audio::layout::HostKind;
use koma_audio::{Backend, OutputError, Renderer, Stream};
use koma_core::fakes::MemoryRandomAccess;
use koma_core::{Interrupt, SourceId, VPath};
use koma_ffmpeg::{Demuxer, MediaInfo, Packet};
use koma_render::{SharedGpu, SubtitleSlot, SubtitleStaging, wgpu};
use koma_subs::bitmap::BitmapImage;
use koma_subs::{Rect, SubtitleCanvas};

use crate::picture::subtitle_image;
use crate::worker::lock;

/// H.264 and AAC in MP4: 2 s, 50 pictures, a keyframe each second.
pub(crate) const H264_AAC_MP4: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/h264-aac.mp4");
/// The MP4's streams in MPEG-TS.
pub(crate) const H264_AAC_TS: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/h264-aac.ts");
/// HEVC Main 10, two audio streams, a subtitle, chapters and an attachment in Matroska.
pub(crate) const HEVC10_FEATURES_MKV: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/hevc10-features.mkv");
/// HEVC Main 10, BT.2020/PQ with SMPTE ST 2086 mastering display and CTA-861.3 content light metadata.
pub(crate) const HDR10_META_MKV: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/hdr10-meta.mkv");
/// 1 s of AV1 and FLAC in Matroska: 1000 Hz on the left, 500 Hz on the right, at 48 kHz.
pub(crate) const AV1_FLAC_MKV: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/av1-flac.mkv");
/// The sound of [`AV1_FLAC_MKV`] as 16-bit samples.
pub(crate) const SINES: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/sine-1000-500-s16le.raw");

/// 2 s of H.264 in Matroska with an ASS track and an attached font.
pub(crate) const SUBS_ASS_FONT_MKV: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-ass-font.mkv");
/// 2 s of H.264 in Matroska with a PGS, a `VobSub` and a DVB subtitle track.
pub(crate) const SUBS_BITMAP_MKV: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-bitmap.mkv");
/// The PGS stream of [`SUBS_BITMAP_MKV`] with a packet for every segment.
pub(crate) const SUBS_PGS_SUP: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/subs-pgs.sup");
/// 2 s of H.264 in MP4 with a `mov_text` track.
pub(crate) const SUBS_MOVTEXT_MP4: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-movtext.mp4");

/// Sidecar files with the same two lines: `Hello, Koma.` from 0.2 to 0.8 s, and `Second line.` from 1.0 to 1.8 s.
pub(crate) const SUBS_SRT: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/subs-srt.srt");
pub(crate) const SUBS_WEBVTT: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-webvtt.vtt");
pub(crate) const SUBS_ASS: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/subs-ass.ass");
pub(crate) const SUBS_TTML: &[u8] = include_bytes!("../../koma-ffmpeg/tests/media/subs-ttml.ttml");
/// Frame numbers without a frame rate: at 25 pictures a second the times of the others.
pub(crate) const SUBS_MICRODVD: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-microdvd.sub");
/// The first line is Russian for "hello", in Windows-1251.
pub(crate) const SUBS_CP1251: &[u8] =
    include_bytes!("../../koma-ffmpeg/tests/media/subs-cp1251.srt");

/// The one GPU device of the test process, held by one test at a time.
///
/// Tests must not open another one: a second Vulkan instance can crash the loader (ADR-0057). The lock is needed because
/// a poll in one test can take another test's finished buffer mappings and run their callbacks after that test's own
/// poll has returned.
///
/// Panics when no usable adapter exists (ADR-0045: GPU tests never skip).
pub(crate) fn shared_gpu() -> MutexGuard<'static, SharedGpu> {
    static GPU: LazyLock<Mutex<SharedGpu>> =
        LazyLock::new(|| Mutex::new(koma_render::open_device().expect("test GPU adapter")));
    lock(&GPU)
}

/// A small canvas with content, and the canvas in a buffer of `ring` when one is free.
pub(crate) fn staged_line(ring: &mut SubtitleStaging) -> (SubtitleCanvas, Option<SubtitleSlot>) {
    let mut canvas = SubtitleCanvas::new(8, 4).unwrap();
    let opaque = BitmapImage::from_indexed(2, 1, 2, 1, 2, &[0, 0], &[u32::MAX]).unwrap();
    let video = Rect {
        x: 0,
        y: 0,
        width: 8,
        height: 4,
    };
    canvas.compose_bitmaps(&[opaque], (8, 4), video);
    let staged = ring.write(&subtitle_image(&canvas)).ok();
    (canvas, staged)
}

/// How many buffers of `ring` are free, once those that were dropped have come back. The caller holds
/// [`shared_gpu`], so no other test's poll takes their callbacks; the poll waits as long as a software GPU needs.
pub(crate) fn free_buffers(device: &wgpu::Device, ring: &mut SubtitleStaging) -> usize {
    let come_back = || device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    come_back();
    // Bounded, so that a ring that never fills up cannot take all memory.
    let slots: Vec<_> = std::iter::from_fn(|| staged_line(ring).1)
        .take(16)
        .collect();
    let count = slots.len();
    drop(slots);
    come_back();
    count
}

/// A demuxer over a copy of `clip`.
pub(crate) fn demuxer(clip: &[u8]) -> Demuxer {
    koma_ffmpeg::init().unwrap();
    let interrupt = Interrupt::new();
    let source = MemoryRandomAccess::new(clip.to_vec(), interrupt.clone());
    Demuxer::open(Box::new(source), interrupt).unwrap()
}

/// What `clip` says about itself.
pub(crate) fn info(clip: &[u8]) -> MediaInfo {
    demuxer(clip).info().clone()
}

/// The clip with the data of these packets of one stream destroyed.
pub(crate) fn damaged(clip: &[u8], stream: usize, numbers: Range<usize>) -> Vec<u8> {
    let mut damaged = clip.to_vec();
    let mut file = demuxer(clip);
    file.set_active_streams(&[stream]);
    let mut packet = Packet::new().unwrap();
    let mut number = 0;
    while file.read_packet(&mut packet).unwrap() {
        if numbers.contains(&number) {
            let data = packet.data();
            let mut windows = clip.windows(data.len());
            let at = windows.position(|window| window == data).unwrap();
            damaged[at..at + data.len()].fill(0xff);
        }
        number += 1;
    }
    damaged
}

/// The path of a file called `name`.
pub(crate) fn path(name: &str) -> VPath {
    VPath::new(SourceId(1), name).unwrap()
}

/// Changes to the MPEG-TS clip, which is a row of packets of 188 bytes.
pub(crate) mod ts {
    use std::ops::RangeBounds;

    /// The packet ids of the clip's streams.
    pub(crate) const VIDEO: u16 = 0x100;
    pub(crate) const AUDIO: u16 = 0x101;

    const PACKET: usize = 188;

    fn pid(packet: &[u8]) -> u16 {
        u16::from_be_bytes([packet[1] & 0x1f, packet[2]])
    }

    /// The clip without the packets of one stream that start in these bytes.
    pub(crate) fn without(clip: &[u8], stream: u16, bytes: impl RangeBounds<usize>) -> Vec<u8> {
        let packets = clip.chunks(PACKET).enumerate();
        let kept =
            packets.filter(|(n, packet)| !bytes.contains(&(n * PACKET)) || pid(packet) != stream);
        kept.flat_map(|(_, packet)| packet).copied().collect()
    }

    /// The clip with all times moved by `first` seconds, and by `second` from its middle on.
    pub(crate) fn shifted(clip: &[u8], first: u64, second: u64) -> Vec<u8> {
        let mut clip = clip.to_vec();
        let middle = clip.len() / 2;
        for (n, packet) in clip.chunks_mut(PACKET).enumerate() {
            let by = if n * PACKET < middle { first } else { second } * 90_000;
            let (has_start, has_field) = (packet[1] & 0x40 != 0, packet[3] & 0x20 != 0);
            let mut at = 4;
            if has_field {
                let length = usize::from(packet[4]);
                if length > 6 && packet[5] & 0x10 != 0 {
                    shift_clock(&mut packet[6..12], by);
                }
                at += 1 + length;
            }
            if has_start && matches!(pid(packet), VIDEO | AUDIO) {
                // Each has a PTS, and some have a DTS too.
                shift_stamp(&mut packet[at + 9..at + 14], by);
                if packet[at + 7] >> 6 == 3 {
                    shift_stamp(&mut packet[at + 14..at + 19], by);
                }
            }
        }
        clip
    }

    /// A program clock reference: 33 bits of 90 kHz, and then others.
    fn shift_clock(field: &mut [u8], by: u64) {
        let old = field
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        let new = (old + (by << 15)).to_be_bytes();
        field.copy_from_slice(&new[2..]);
    }

    /// A PTS or DTS: 33 bits of 90 kHz in three groups, each followed by a set bit.
    fn shift_stamp(field: &mut [u8], by: u64) {
        let old = field
            .iter()
            .fold(0, |sum, byte| sum << 8 | u64::from(*byte));
        let time = (old >> 3 & 0x1_c000_0000) | (old >> 2 & 0x3fff_8000) | (old >> 1 & 0x7fff);
        let time = time + by;
        let mark = old & 0xf0_0000_0000 | 0x01_0001_0001;
        let new = (time & 0x1_c000_0000) << 3 | (time & 0x3fff_8000) << 2 | (time & 0x7fff) << 1;
        field.copy_from_slice(&(mark | new).to_be_bytes()[3..]);
    }
}

/// A sound device that the test runs by hand.
#[derive(Clone)]
pub(crate) struct FakeDevice(Arc<Mutex<Device>>);

pub(crate) struct Device {
    /// What the device says about itself.
    pub(crate) info: Result<DeviceInfo, OutputError>,
    /// What opening and starting come to.
    pub(crate) open: Result<(), OutputError>,
    pub(crate) play: Result<(), OutputError>,
    /// The stream that is open.
    stream: Option<(Renderer, Ended)>,
    runs: bool,
    /// The player's time, in nanoseconds.
    pub(crate) at: i64,
}

impl FakeDevice {
    pub(crate) fn new(rate: u32, channels: u16) -> Self {
        let device = Device {
            info: Ok(DeviceInfo {
                host: HostKind::PulseAudio,
                rate,
                channels,
            }),
            open: Ok(()),
            play: Ok(()),
            stream: None,
            runs: false,
            at: 0,
        };
        Self(Arc::new(Mutex::new(device)))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Device> {
        lock(&self.0)
    }

    /// Plays 10 ms, which sound at once, and returns them. `None` while nothing runs.
    pub(crate) fn play(&self) -> Option<Vec<f32>> {
        let mut device = self.lock();
        let device = &mut *device;
        let (renderer, _) = device.stream.as_mut().filter(|_| device.runs)?;
        let info = device.info.unwrap();
        let mut out = vec![0.0; info.rate as usize / 100 * usize::from(info.channels)];
        renderer.render(&mut out, device.at);
        device.at += 10_000_000;
        Some(out)
    }

    /// Lets the callback fail, as by a panic.
    pub(crate) fn fail(&self) {
        let mut device = self.lock();
        let (renderer, _) = device.stream.as_mut().unwrap();
        renderer.fail();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.lock().stream.is_some()
    }

    /// Takes the device away.
    pub(crate) fn lose(&self) {
        let stream = self.lock().stream.take();
        let (_, ended) = stream.unwrap();
        ended(OutputError::NoDevice);
    }
}

impl Backend for FakeDevice {
    fn device(&mut self) -> Result<DeviceInfo, OutputError> {
        self.lock().info
    }

    fn open(
        &mut self,
        _: &StreamPlan,
        renderer: Renderer,
        _: Instant,
        ended: Ended,
    ) -> Result<Box<dyn Stream>, OutputError> {
        let mut device = self.lock();
        device.open?;
        // Two at once would both be heard.
        assert!(device.stream.is_none());
        device.stream = Some((renderer, ended));
        Ok(Box::new(FakeStream(self.clone())))
    }
}

struct FakeStream(FakeDevice);

impl Stream for FakeStream {
    fn play(&self) -> Result<(), OutputError> {
        let mut device = self.0.lock();
        device.runs = device.play.is_ok();
        device.play
    }

    fn suspend(&self) -> Result<(), OutputError> {
        self.0.lock().runs = false;
        Ok(())
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        let mut device = self.0.lock();
        device.stream = None;
        device.runs = false;
    }
}
