//! Tests of the sources and geometry, and of the worker: real clips and real `libass`, the worker stepped by hand.

use std::iter;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};

use koma_audio::Position;
use koma_core::fakes::MemoryRandomAccess;
use koma_core::{
    ColourDescription, ColourMatrix, ColourRange, Interrupt, MediaTime, PixelFormat, Playable,
    PlaybackError, RandomAccess, Segment, SourceError, SubtitleColour, TextStyle, Track, TrackId,
    TrackKind, TrackSource,
};
use koma_ffmpeg::{Packet, Rational, VideoFrame};
use koma_render::{SubtitleSlot, wgpu};
use koma_subs::text::MAX_TEXT_BYTES;
use koma_subs::{MAX_SCRIPT_BYTES, SubtitleCanvas, VideoColour, VideoMatrix};

use super::bitmap::{Bitmaps, Supply};
use super::queue::{CanvasQueue, Visible};
use super::text::{Arrived, Fed, Sources, lasts, part_order, renumber};
use super::worker::{SubtitleCommand, SubtitleNote, SubtitleWorker, next_time, settle};
use super::*;
use crate::demux::Opener;
use crate::frames::{FrameQueue, Shown};
use crate::resolve::playable;
use crate::test_media::{
    HEVC10_FEATURES_MKV, SUBS_ASS, SUBS_ASS_FONT_MKV, SUBS_BITMAP_MKV, SUBS_CP1251, SUBS_MICRODVD,
    SUBS_MOVTEXT_MP4, SUBS_PGS_SUP, SUBS_SRT, SUBS_TTML, SUBS_WEBVTT, demuxer, info, path,
    shared_gpu,
};
use crate::worker::{Step, Worker};

/// The kind of the source for a stream, and the header or error it has.
fn source(clip: &[u8], stream: usize) -> (&'static str, Vec<u8>) {
    match SubtitleSource::open(&demuxer(clip), stream) {
        SubtitleSource::Ass(header) => ("ass", header.to_vec()),
        SubtitleSource::Text(decoder) => ("text", decoder.subtitle_header().to_vec()),
        SubtitleSource::Bitmap(decoder) => ("bitmap", decoder.subtitle_header().to_vec()),
        SubtitleSource::Unsupported(error) => ("unsupported", error.to_string().into_bytes()),
    }
}

#[test]
fn each_codec_gets_its_kind_of_source() {
    let header = demuxer(SUBS_ASS_FONT_MKV).codec_private(1).to_vec();
    assert!(header.starts_with(b"[Script Info]"));
    assert_eq!(source(SUBS_ASS_FONT_MKV, 1), ("ass", header));
    for (clip, stream) in [(HEVC10_FEATURES_MKV, 3), (SUBS_MOVTEXT_MP4, 1)] {
        let (kind, header) = source(clip, stream);
        assert_eq!((kind, header.is_empty()), ("text", false));
    }
    for stream in 1..4 {
        assert_eq!(source(SUBS_BITMAP_MKV, stream), ("bitmap", Vec::new()));
    }
    // Not a subtitle stream, and no stream at all.
    for stream in [0, 99] {
        let failed = PlaybackError::Failed.to_string().into_bytes();
        assert_eq!(source(SUBS_BITMAP_MKV, stream), ("unsupported", failed));
    }
}

fn attachment<'a>(name: &str, mime: &str, data: &'a [u8]) -> Attachment<'a> {
    Attachment {
        name: name.to_owned(),
        mime: mime.to_owned(),
        data,
    }
}

#[test]
fn fonts_are_copied_in_order_within_the_limit() {
    let files = [
        attachment("a.ttf", "font/ttf", b"1234"),
        attachment("cover.png", "image/png", b"123456789"),
        attachment("b.otf", "", b"123"),
        attachment("c.ttf", "", b"12"),
        attachment("d.ttf", "", b""),
    ];
    let names = |limit| {
        let fonts = fonts(files.iter().cloned(), limit);
        fonts.into_iter().map(|font| font.name).collect::<Vec<_>>()
    };
    assert_eq!(names(9), ["a.ttf", "b.otf", "c.ttf", "d.ttf"]);
    // Nothing follows the first that does not fit.
    assert_eq!(names(8), ["a.ttf", "b.otf"]);
    assert_eq!(names(4), ["a.ttf"]);
    assert!(names(3).is_empty());
    let font = fonts(files.iter().cloned(), 4).remove(0);
    assert_eq!(&*font.data, b"1234");
}

fn video(width: Option<u32>, height: Option<u32>) -> VideoInfo {
    VideoInfo {
        width,
        height,
        sample_aspect_ratio: None,
        frame_rate: None,
        pixel_format: PixelFormat::Yuv420p,
        raw_pixel_format: 0,
        colour: ColourDescription::default(),
    }
}

#[test]
fn the_geometry_has_the_colour_the_picture_is_shown_with() {
    let mut info = video(Some(320), Some(240));
    let plain = VideoGeometry {
        width: 320,
        height: 240,
        sample_aspect: (4, 3),
        colour: VideoColour {
            matrix: VideoMatrix::Bt601,
            full_range: false,
        },
        frame_rate: None,
    };
    assert_eq!(VideoGeometry::new(&info, (4, 3)), Some(plain));
    info.colour.matrix = ColourMatrix::Bt709;
    info.colour.range = ColourRange::Full;
    info.frame_rate = Some(Rational {
        num: 30_000,
        den: 1_001,
    });
    let geometry = VideoGeometry::new(&info, (0, 1)).unwrap();
    assert_eq!(geometry.colour.matrix, VideoMatrix::Bt709);
    assert!(geometry.colour.full_range);
    assert_eq!(geometry.frame_rate, Some(30_000.0 / 1_001.0));
    info.colour.matrix = ColourMatrix::Bt2020Ncl;
    let geometry = VideoGeometry::new(&info, (0, 1)).unwrap();
    assert_eq!(geometry.colour.matrix, VideoMatrix::Bt2020);
    // Without a size there is none.
    for (width, height) in [(None, Some(240)), (Some(320), None)] {
        assert_eq!(VideoGeometry::new(&video(width, height), (1, 1)), None);
    }
}

/// The ASS track of the clip with the attached font: `Hello, Koma.` from 0.2 to 0.8 s, `Second line.` from 1.0 to 1.8 s.
const ASS: TrackId = TrackId(1);
/// The forced SRT track: `Sign one` and `Sign two`, at the same times.
const SRT: TrackId = TrackId(2);
/// The `mov_text` track, at the same times.
const MOV: TrackId = TrackId(3);
/// A track that a test describes itself.
const ODD: TrackId = TrackId(9);

/// A pixel of an opaque yellow glyph, and of a white one.
const YELLOW: [u8; 4] = [255, 226, 122, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

/// The packets of one stream of `clip`.
fn packets(clip: &[u8], stream: usize) -> Vec<Packet> {
    let mut file = demuxer(clip);
    file.set_active_streams(&[stream]);
    let mut packets = Vec::new();
    loop {
        let mut packet = Packet::new().unwrap();
        if !file.read_packet(&mut packet).unwrap() {
            return packets;
        }
        packets.push(packet);
    }
}

/// The packet as the demux thread stores it, for a file that is the first part.
fn stored(packet: Packet) -> StoredPacket {
    StoredPacket {
        start: packet.dts().or(packet.pts()).unwrap(),
        shift: 0,
        duration: packet.duration(),
        segment: 0,
        packet,
        number: 0,
        hash: 0,
    }
}

/// A packet with these bytes and no times of its own.
fn made(millis: i64, duration: Option<i64>, data: &[u8]) -> StoredPacket {
    StoredPacket {
        start: ms(millis),
        shift: 0,
        duration: duration.map(ms),
        segment: 0,
        packet: Packet::from_data(data).unwrap(),
        number: 0,
        hash: 0,
    }
}

/// Where the clip, stream and packet number of each track come from.
fn origin(track: TrackId) -> (&'static [u8], usize) {
    match track {
        ASS => (SUBS_ASS_FONT_MKV, 1),
        SRT => (HEVC10_FEATURES_MKV, 3),
        _ => (SUBS_MOVTEXT_MP4, 1),
    }
}

/// The `number`th packet of the clip of `track`, at its own time.
fn line(track: TrackId, number: usize) -> StoredPacket {
    let (clip, stream) = origin(track);
    stored(packets(clip, stream).swap_remove(number))
}

/// The same line, met at a reading that closed a jump of the times by `by` milliseconds.
fn moved(mut line: StoredPacket, by: i64) -> StoredPacket {
    line.start = ms(line.start.as_millis() + by);
    line.shift = ms(by).as_nanos();
    line
}

fn describe(store: &SubtitleStore, track: TrackId) {
    let (clip, stream) = origin(track);
    store.describe(track, 0, SubtitleSource::open(&demuxer(clip), stream));
}

fn geometry(width: u32, height: u32) -> VideoGeometry {
    VideoGeometry {
        width,
        height,
        sample_aspect: (1, 1),
        colour: VideoColour {
            matrix: VideoMatrix::Bt709,
            full_range: false,
        },
        frame_rate: None,
    }
}

/// A store with a 320 by 240 picture and the fonts of the clip, one of which `libass` refuses.
fn empty_store(limit: usize) -> Arc<SubtitleStore> {
    let store = Arc::new(SubtitleStore::new(limit));
    store.set_video(0, MediaTime::ZERO, geometry(320, 240));
    let mut found = fonts(demuxer(SUBS_ASS_FONT_MKV).attachments(), FONT_LIMIT);
    found.push(Font {
        name: String::new(),
        data: [1].into(),
    });
    store.set_fonts(found);
    store
}

/// A store with the three text tracks of the clips.
fn full_store() -> Arc<SubtitleStore> {
    let store = empty_store(STORE_LIMIT);
    for track in [ASS, SRT, MOV] {
        describe(&store, track);
        let (clip, stream) = origin(track);
        for packet in packets(clip, stream) {
            store.push(track, stored(packet));
        }
    }
    store
}

/// A store that holds one line of `track` and no more, with the first line in it.
fn one_line_store(track: TrackId) -> Arc<SubtitleStore> {
    let store = empty_store(cost(&line(track, 0).packet));
    describe(&store, track);
    store.push(track, line(track, 0));
    store
}

/// Puts the first line out of the store, by one that is nearer to the playhead.
fn evict(store: &SubtitleStore, track: TrackId) {
    store.set_playhead(0, ms(10_000));
    store.push(track, line(track, 1));
    store.set_playhead(0, ms(0));
}

fn film() -> Arc<Playable> {
    let part = (path("film"), info(SUBS_ASS_FONT_MKV));
    Arc::new(playable(&[part], &[]).unwrap())
}

/// The worker with the queues around it, and what the viewer sees.
struct Bench {
    worker: SubtitleWorker,
    frames: Arc<FrameQueue>,
    canvases: Arc<CanvasQueue>,
    notes: Receiver<SubtitleNote>,
    store: Arc<SubtitleStore>,
    visible: Visible,
    shown: Shown,
    epoch: u32,
    /// Stops the worker's reads.
    interrupt: Interrupt,
    /// How often a file beside the film was opened.
    opened: Arc<AtomicUsize>,
}

impl Bench {
    fn with(store: Arc<SubtitleStore>) -> Self {
        Self::on(store, None)
    }

    fn on(store: Arc<SubtitleStore>, staging_device: Option<wgpu::Device>) -> Self {
        let frames = Arc::new(FrameQueue::new());
        let canvases = Arc::new(CanvasQueue::default());
        let (tell, notes) = mpsc::channel();
        let interrupt = Interrupt::new();
        let opened = Arc::new(AtomicUsize::new(0));
        let worker = SubtitleWorker::new(
            frames.clone(),
            canvases.clone(),
            files(opened.clone()),
            interrupt.clone(),
            staging_device,
            move |note| tell.send(note).unwrap(),
        );
        let mut bench = Self {
            worker,
            frames,
            canvases,
            notes,
            store: store.clone(),
            visible: Visible::default(),
            shown: Shown::default(),
            epoch: 0,
            interrupt,
            opened,
        };
        bench.film(1, store);
        bench
    }

    fn new() -> Self {
        Self::with(full_store())
    }

    /// A bench that shows `track`.
    fn selected(track: TrackId) -> Self {
        let mut bench = Self::new();
        bench.send(SubtitleCommand::Select(Some(track)));
        bench
    }

    fn send(&mut self, command: SubtitleCommand) {
        self.worker.command(command);
    }

    fn film(&mut self, number: u32, store: Arc<SubtitleStore>) {
        self.store = store.clone();
        let playable = film();
        self.send(SubtitleCommand::Film {
            number,
            playable,
            store,
        });
    }

    fn push(&self, millis: i64) {
        let mut frame = VideoFrame::new().unwrap();
        let pushed = self.frames.push(&mut frame, &mut None, ms(millis));
        assert!(pushed.unwrap(), "no room for {millis}");
    }

    fn step(&mut self) -> Step {
        self.worker.step()
    }

    /// Steps until the worker has nothing to do.
    fn run(&mut self) {
        let idle = (0..100).any(|_| self.step() != Step::Busy);
        assert!(idle, "the worker does not come to rest");
    }

    /// The canvas shown with the picture at `millis`.
    fn take(&mut self, millis: i64) -> Option<&SubtitleCanvas> {
        let picture = Some((self.epoch, ms(millis)));
        assert!(!self.canvases.take(&mut self.visible, picture));
        self.visible.canvas.as_ref()
    }

    fn pixels(&mut self, millis: i64) -> Option<Vec<u8>> {
        self.take(millis).map(|canvas| canvas.pixels().to_vec())
    }

    /// Pushes a picture, lets the worker draw, and gives what shows with the picture.
    fn draw(&mut self, millis: i64) -> Option<Vec<u8>> {
        self.push(millis);
        self.run();
        self.pixels(millis)
    }

    /// Puts the picture of `millis` on the screen.
    fn show(&mut self, millis: i64) {
        let at = Position {
            epoch: self.epoch,
            media: ms(millis),
        };
        self.frames.take(&mut self.shown, Some(at));
    }

    fn seek(&mut self, epoch: u32) {
        self.frames.restart(epoch);
        self.epoch = epoch;
    }

    fn notes(&self) -> Vec<SubtitleNote> {
        self.notes.try_iter().collect()
    }
}

/// What the track shows with the picture at `millis` when nothing came before.
fn drawn(track: TrackId, millis: i64) -> Vec<u8> {
    Bench::selected(track).draw(millis).unwrap()
}

fn has(pixels: &[u8], colour: [u8; 4]) -> bool {
    pixels.chunks_exact(4).any(|pixel| pixel == colour)
}

fn failed(track: TrackId, error: PlaybackError) -> SubtitleNote {
    SubtitleNote::Failed {
        number: 1,
        track,
        error,
    }
}

fn output(bench: &mut Bench, width: u32, height: u32) {
    bench.send(SubtitleCommand::Output((width, height)));
}

fn style(colour: SubtitleColour) -> SubtitleCommand {
    SubtitleCommand::Style(TextStyle {
        colour,
        ..TextStyle::default()
    })
}

#[test]
fn an_embedded_ass_cue_is_drawn_and_cleared() {
    let mut bench = Bench::selected(ASS);
    bench.push(400);
    bench.push(900);
    bench.run();
    // The second change waits for its picture.
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    let canvas = bench.take(400).unwrap();
    assert_eq!((canvas.width(), canvas.height()), (320, 240));
    assert!(canvas.dirty().is_some());
    assert!(bench.take(900).is_none());
}

#[test]
fn an_srt_track_is_drawn_with_the_viewers_style() {
    for (colour, has_it, lacks) in [
        (SubtitleColour::Yellow, YELLOW, WHITE),
        (SubtitleColour::White, WHITE, YELLOW),
    ] {
        let mut bench = Bench::selected(SRT);
        output(&mut bench, 1280, 960);
        bench.send(style(colour));
        let pixels = bench.draw(400).unwrap();
        assert!(has(&pixels, has_it) && !has(&pixels, lacks), "{colour:?}");
    }
}

#[test]
fn a_style_change_draws_text_anew() {
    let mut bench = Bench::selected(SRT);
    output(&mut bench, 1280, 960);
    assert!(has(&bench.draw(400).unwrap(), WHITE));
    bench.send(style(SubtitleColour::Yellow));
    bench.run();
    assert!(has(&bench.pixels(400).unwrap(), YELLOW));
}

#[test]
fn a_style_change_keeps_the_ass_lines_that_were_fed() {
    // What has left the store is still in the track, because it is not loaded again.
    let mut bench = Bench::with(one_line_store(ASS));
    bench.send(SubtitleCommand::Select(Some(ASS)));
    let before = bench.draw(400).unwrap();
    evict(&bench.store, ASS);
    bench.send(style(SubtitleColour::Yellow));
    bench.run();
    assert_eq!(bench.pixels(400), Some(before));
}

#[test]
fn a_mov_text_track_is_drawn() {
    let mut bench = Bench::selected(MOV);
    assert!(bench.draw(400).is_some());
    assert!(bench.draw(900).is_none());
    assert!(bench.draw(1_100).is_some());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn switching_tracks_draws_the_other_one_at_once() {
    let mut bench = Bench::selected(ASS);
    let first = bench.draw(400).unwrap();
    bench.notes();
    bench.send(SubtitleCommand::Select(Some(SRT)));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    let second = bench.pixels(400).unwrap();
    assert_ne!(first, second);
    assert_eq!(second, drawn(SRT, 400));
    // And back, from the lines that are still stored.
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench.run();
    assert_eq!(bench.pixels(400), Some(first));
}

#[test]
fn seeking_back_draws_the_same_canvas_again() {
    let mut bench = Bench::selected(ASS);
    let first = bench.draw(400).unwrap();
    bench.seek(1);
    assert_eq!(bench.draw(400), Some(first.clone()));
    bench.seek(2);
    assert_eq!(bench.draw(900), None);
    bench.seek(3);
    assert_eq!(bench.draw(400), Some(first));
}

#[test]
fn selecting_while_paused_draws_the_cue_and_says_so() {
    let mut bench = Bench::new();
    bench.push(400);
    bench.show(400);
    bench.push(440);
    bench.run();
    assert_eq!(bench.notes(), []);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_some());
}

#[test]
fn a_change_for_the_picture_on_the_screen_is_told() {
    let mut bench = Bench::selected(ASS);
    bench.push(0);
    bench.push(400);
    assert_eq!(bench.step(), Step::Busy);
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    // The picture of the cue comes before its canvas, and the player is paused there.
    bench.show(400);
    assert!(bench.take(400).is_none());
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_some());
}

#[test]
fn a_delay_change_redraws_while_paused() {
    let mut bench = Bench::selected(ASS);
    bench.push(400);
    bench.show(400);
    bench.run();
    assert!(bench.take(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Delay(ms(500)));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_none());
    // A negative delay shows what comes later.
    bench.send(SubtitleCommand::Delay(ms(-600)));
    bench.run();
    let later = bench.pixels(400).unwrap();
    assert_eq!(later, drawn(ASS, 1_000));
}

#[test]
fn a_redraw_is_told_even_when_nothing_differs() {
    let mut bench = Bench::selected(ASS);
    let first = bench.draw(400);
    bench.notes();
    bench.send(SubtitleCommand::Delay(MediaTime::ZERO));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.pixels(400), first);
}

#[test]
fn unchanged_content_is_published_once() {
    let mut bench = Bench::selected(ASS);
    for millis in [300, 400, 500] {
        bench.push(millis);
    }
    bench.run();
    assert!(bench.canvases.has_room());
    assert!(bench.take(300).is_some() && bench.visible.fresh);
    for millis in [400, 500] {
        assert!(bench.take(millis).is_some() && !bench.visible.fresh);
    }
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn no_render_without_room() {
    let mut bench = Bench::selected(ASS);
    for millis in [0, 400, 900, 1_100] {
        bench.push(millis);
    }
    bench.run();
    assert!(!bench.canvases.has_room());
    // Two changes wait: nothing at 0, and the first cue.
    assert_eq!(bench.pixels(1_100), Some(drawn(ASS, 400)));
    bench.run();
    assert_eq!(bench.pixels(1_100), Some(drawn(ASS, 1_100)));
}

#[test]
fn a_hidden_window_does_not_stall_the_worker() {
    let mut bench = Bench::selected(ASS);
    for millis in (0..=1_500).step_by(100) {
        bench.push(millis);
        let heard = Position {
            epoch: 0,
            media: ms(millis),
        };
        bench.frames.trim(heard);
        bench.run();
    }
    assert_eq!(bench.pixels(1_500), Some(drawn(ASS, 1_500)));
}

#[test]
fn a_new_output_size_replaces_the_canvases() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(400).is_some());
    output(&mut bench, 640, 480);
    bench.run();
    // The canvas of the old size is on the screen until now, and comes back after the change of size.
    let canvas = bench.take(400).unwrap();
    assert_eq!((canvas.width(), canvas.height()), (640, 480));
    assert!(bench.draw(900).is_none());
    for millis in [1_100, 1_900, 1_100] {
        bench.seek(bench.epoch + 1);
        bench.push(millis);
        bench.run();
        let size = bench.take(millis).map(SubtitleCanvas::width);
        assert_eq!(size, (millis == 1_100).then_some(640), "{millis}");
    }
}

#[test]
fn a_spare_of_another_size_is_dropped() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(400).is_some());
    assert!(bench.draw(900).is_none());
    // The canvas of the first cue is a spare now.
    output(&mut bench, 640, 480);
    bench.run();
    bench.seek(1);
    assert!(bench.draw(400).is_some());
    assert_eq!(bench.take(400).map(SubtitleCanvas::width), Some(640));
}

#[test]
fn a_new_geometry_redraws_at_its_size() {
    let mut bench = Bench::selected(ASS);
    bench.push(400);
    bench.run();
    assert_eq!(bench.take(400).map(SubtitleCanvas::width), Some(320));
    bench.notes();
    bench
        .store
        .set_video(0, MediaTime::ZERO, geometry(640, 480));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.take(400).map(SubtitleCanvas::width), Some(640));
}

#[test]
fn a_part_with_another_size_is_drawn_ahead_at_that_size() {
    let mut bench = Bench::selected(ASS);
    bench.store.set_video(1, ms(1_000), geometry(640, 480));
    bench.push(400);
    bench.push(1_100);
    bench.run();
    assert_eq!(bench.take(400).map(SubtitleCanvas::width), Some(320));
    assert_eq!(bench.take(1_100).map(SubtitleCanvas::width), Some(640));
    // Each part's first change is one for another size.
    assert_eq!(
        bench.notes(),
        [SubtitleNote::Changed, SubtitleNote::Changed]
    );
    // Its first picture on the screen draws once more, and then all rests.
    bench.show(1_100);
    bench.run();
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn an_unchanged_cue_of_a_part_with_another_video_is_published_once() {
    let mut bench = Bench::selected(ASS);
    bench.store.set_video(1, ms(1_000), geometry(640, 480));
    bench.push(400);
    bench.show(400);
    bench.run();
    assert!(bench.take(400).is_some());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    // The window is hidden from here on: the picture of the first part stays the one on the screen.
    for millis in [1_100, 1_200, 1_300, 1_400] {
        bench.push(millis);
    }
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.canvases.has_room());
}

#[test]
fn an_empty_output_from_the_start_draws_nothing() {
    let mut bench = Bench::selected(ASS);
    output(&mut bench, 0, 0);
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), []);
    output(&mut bench, 320, 240);
    bench.run();
    assert!(bench.take(400).is_some());
}

#[test]
fn ass_lines_of_a_later_part_are_not_taken_for_repeats() {
    let store = empty_store(STORE_LIMIT);
    describe(&store, ASS);
    store.describe(ASS, 1, SubtitleSource::open(&demuxer(SUBS_ASS_FONT_MKV), 1));
    store.push(ASS, line(ASS, 0));
    // The same packet, with the same `ReadOrder`, in a part that starts 2 s later.
    let second = StoredPacket {
        segment: 1,
        ..moved(line(ASS, 0), 2_000)
    };
    store.push(ASS, second);
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    let first = bench.draw(400).unwrap();
    assert!(bench.draw(900).is_none());
    assert_eq!(bench.draw(2_400), Some(first));
}

#[test]
fn a_later_part_numbers_its_ass_lines_apart() {
    let apart = |line: &[u8], segment| {
        part_order(line, segment).map(|line| String::from_utf8(line).unwrap())
    };
    assert_eq!(apart(b"3,0,x", 0), None);
    assert_eq!(apart(b"3,0,x", 1).as_deref(), Some("1048579,0,x"));
    assert_eq!(apart(b"3,0,x", 2).as_deref(), Some("2097155,0,x"));
    // Only 20 bits of the number in the file count.
    assert_eq!(apart(b"1048581,x", 1).as_deref(), Some("1048581,x"));
    assert_eq!(apart(b"2097157,x", 1).as_deref(), Some("1048581,x"));
    // What is no number stays as it is.
    for line in [&b"no,x"[..], b"-1,x", b",x", b"7", b"\xff,x"] {
        assert_eq!(apart(line, 1), None);
    }
}

#[test]
fn a_stale_track_is_loaded_again_once_and_then_left_to_load() {
    // To draw again before, loaded before, what each feed finds; loaded after, to draw again after.
    for (before, loaded, found, stays, after) in [
        (false, true, &[false][..], true, false),
        (false, false, &[false], true, true),
        (true, false, &[false], true, true),
        (false, true, &[true, false], true, true),
        (false, true, &[true, true], false, true),
    ] {
        let mut fed = loaded.then(Fed::default);
        let mut redraw = before;
        let mut script = found.iter();
        let earliest = settle(&mut fed, &mut redraw, |fed| {
            fed.get_or_insert_default();
            let stale = *script.next().expect("no more feeds");
            let earliest = Some(ms(7));
            Ok::<_, ()>(Arrived { stale, earliest })
        });
        assert_eq!(earliest, Ok(Some(ms(7))), "{found:?}");
        assert_eq!(script.len(), 0, "{found:?}");
        assert_eq!(
            (fed.is_some(), redraw),
            (stays, after),
            "{loaded} {found:?}"
        );
    }
}

#[test]
fn nothing_is_drawn_without_a_geometry_or_an_output() {
    let store = Arc::new(SubtitleStore::new(STORE_LIMIT));
    describe(&store, ASS);
    store.push(ASS, line(ASS, 0));
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    assert!(bench.draw(400).is_none());
    bench
        .store
        .set_video(0, MediaTime::ZERO, geometry(320, 240));
    bench.run();
    assert!(bench.take(400).is_some());
    bench.notes();
    output(&mut bench, 0, 0);
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn switching_off_frees_the_canvases() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Select(None));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_none() && bench.visible.fresh);
    // Also the one that has just come back goes.
    bench.run();
    assert!(bench.canvases.spare().is_none());
    assert_eq!(bench.notes(), []);
}

/// A bench that shows the ASS track and stages its canvases.
fn staging(gpu: &wgpu::Device) -> Bench {
    let mut bench = Bench::on(full_store(), Some(gpu.clone()));
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench
}

/// The upload buffers of as many cues as get one. Stops at 6, one more than there are, so that a ring that never fills up
/// fails the test instead of taking all memory.
fn staged_cues(bench: &mut Bench) -> Vec<SubtitleSlot> {
    iter::from_fn(|| staged_cue(bench)).take(6).collect()
}

/// Draws the cue at 400 ms, takes it, and gives its upload buffer.
fn staged_cue(bench: &mut Bench) -> Option<SubtitleSlot> {
    // Draws again what is there already.
    bench.send(SubtitleCommand::Delay(ms(0)));
    bench.run();
    assert!(bench.take(400).is_some());
    assert!(bench.visible.fresh);
    bench.visible.staged.take()
}

#[test]
fn a_canvas_is_staged_when_there_is_a_device() {
    let mut bench = Bench::selected(ASS);
    bench.push(400);
    assert!(staged_cue(&mut bench).is_none());

    let gpu = shared_gpu();
    let mut bench = staging(&gpu.device);
    bench.push(400);
    assert!(staged_cue(&mut bench).is_some());
    // A change to nothing has nothing to stage.
    assert!(bench.draw(900).is_none());
    assert!(bench.visible.fresh && bench.visible.staged.is_none());
}

#[test]
fn without_a_free_upload_buffer_the_canvas_still_shows() {
    let gpu = shared_gpu();
    let mut bench = staging(&gpu.device);
    bench.push(400);
    let held = staged_cues(&mut bench);
    // The canvas of the last one was there without a buffer, or `staged_cue` had failed.
    assert_eq!(held.len(), 5);
    drop(held);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    assert!(staged_cue(&mut bench).is_some());
}

#[test]
fn switching_off_lets_the_upload_buffers_go() {
    let gpu = shared_gpu();
    let mut bench = staging(&gpu.device);
    bench.push(400);
    let held = staged_cues(&mut bench);
    assert_eq!(held.len(), 5);
    bench.send(SubtitleCommand::Select(None));
    bench.run();
    bench.send(SubtitleCommand::Select(Some(ASS)));
    // Every buffer of the old ring is still in use, so this one is of a new ring.
    assert!(staged_cue(&mut bench).is_some());
    drop(held);
}

#[test]
fn another_size_keeps_the_upload_buffers_that_are_large_enough() {
    let gpu = shared_gpu();
    let mut bench = staging(&gpu.device);
    output(&mut bench, 640, 480);
    bench.push(400);
    let held = staged_cues(&mut bench);
    assert_eq!(held.len(), 5);
    output(&mut bench, 320, 240);
    // A new ring would have a free buffer.
    assert!(staged_cue(&mut bench).is_none());
    assert_eq!(
        bench.visible.canvas.as_ref().map(SubtitleCanvas::width),
        Some(320)
    );
    drop(held);
}

#[test]
fn closing_shows_nothing() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Close);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_none());
    // Without a film there is nothing to draw for a selection.
    bench.send(SubtitleCommand::Select(Some(ASS)));
    assert!(bench.draw(440).is_none());
    assert_eq!(bench.notes(), []);
}

#[test]
fn another_film_drops_the_selection_and_keeps_the_settings() {
    let mut bench = Bench::selected(ASS);
    output(&mut bench, 640, 480);
    bench.send(SubtitleCommand::Delay(ms(500)));
    assert!(bench.draw(900).is_some());
    bench.notes();
    bench.film(2, full_store());
    bench.run();
    assert_eq!(bench.notes(), []);
    assert!(bench.draw(940).is_some(), "the screen is not touched");
    bench.seek(1);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench.push(900);
    bench.run();
    assert_eq!(bench.take(900).map(SubtitleCanvas::width), Some(640));
}

#[test]
fn settings_sent_before_a_selection_count() {
    let mut bench = Bench::new();
    output(&mut bench, 1280, 960);
    bench.send(style(SubtitleColour::Yellow));
    bench.send(SubtitleCommand::Select(Some(SRT)));
    assert!(has(&bench.draw(400).unwrap(), YELLOW));
    assert_eq!(bench.take(400).map(SubtitleCanvas::width), Some(1280));
}

#[test]
fn a_line_that_arrives_late_is_drawn() {
    let store = empty_store(STORE_LIMIT);
    describe(&store, SRT);
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(SRT)));
    assert!(bench.draw(200).is_none());
    bench.notes();
    // It starts with the picture that was drawn last.
    bench.store.push(SRT, line(SRT, 0));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.pixels(200), Some(drawn(SRT, 200)));
    // One that starts later changes nothing that was drawn.
    bench.store.push(SRT, line(SRT, 1));
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_late_line_is_judged_by_the_cue_time() {
    let store = empty_store(STORE_LIMIT);
    describe(&store, SRT);
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(SRT)));
    bench.send(SubtitleCommand::Delay(ms(500)));
    assert!(bench.draw(900).is_none());
    bench.notes();
    bench.store.push(SRT, made(500, Some(100), b"later"));
    bench.run();
    assert_eq!(bench.notes(), []);
    bench.store.push(SRT, line(SRT, 0));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.pixels(900).is_some());
}

#[test]
fn a_replaced_line_shows_only_at_its_new_start() {
    for track in [ASS, SRT] {
        let store = empty_store(STORE_LIMIT);
        describe(&store, track);
        store.push(track, line(track, 0));
        let mut bench = Bench::with(store);
        bench.send(SubtitleCommand::Select(Some(track)));
        bench.push(400);
        bench.push(1_100);
        bench.run();
        let first = bench.pixels(400).unwrap();
        assert!(bench.take(1_100).is_none());
        bench.store.push(track, moved(line(track, 0), 800));
        bench.seek(1);
        bench.push(400);
        bench.push(1_100);
        bench.run();
        assert_eq!(bench.pixels(400), None, "{track:?}");
        assert_eq!(bench.pixels(1_100), Some(first), "{track:?}");
    }
}

#[test]
fn a_replaced_line_is_redrawn_while_paused() {
    let store = empty_store(STORE_LIMIT);
    describe(&store, SRT);
    store.push(SRT, line(SRT, 0));
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(SRT)));
    assert!(bench.draw(400).is_some());
    bench.notes();
    // The new start is after the picture, so only the change of the line asks for a redraw.
    bench.store.push(SRT, moved(line(SRT, 0), 800));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.pixels(400), None);
}

#[test]
fn evicted_and_read_again_lines_are_fed_once() {
    let mut bench = Bench::with(one_line_store(SRT));
    bench.send(SubtitleCommand::Select(Some(SRT)));
    let first = bench.draw(400).unwrap();
    evict(&bench.store, SRT);
    assert!(bench.store.push(SRT, line(SRT, 0)));
    bench.run();
    // Fed twice, `libass` would stack the two.
    bench.send(SubtitleCommand::Delay(MediaTime::ZERO));
    bench.run();
    assert_eq!(bench.pixels(400), Some(first));
}

#[test]
fn an_evicted_line_read_again_at_another_start_shows_once() {
    let mut bench = Bench::with(one_line_store(SRT));
    bench.send(SubtitleCommand::Select(Some(SRT)));
    let first = bench.draw(400).unwrap();
    evict(&bench.store, SRT);
    assert!(bench.store.push(SRT, moved(line(SRT, 0), 100)));
    bench.run();
    bench.send(SubtitleCommand::Delay(MediaTime::ZERO));
    bench.run();
    assert_eq!(bench.pixels(400), Some(first));
}

#[test]
fn the_end_of_the_stream_clears_the_last_cue() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(1_760).is_some());
    assert!(bench.draw(1_960).is_none());
}

#[test]
fn a_picture_stamped_far_ahead_does_not_stall_the_subtitles() {
    let hour = 3_600_000;
    let mut bench = Bench::selected(ASS);
    bench.push(0);
    bench.push(hour);
    bench.run();
    // The pictures are dropped because their times are wrong, and right ones follow.
    bench.frames.clear();
    assert_eq!(bench.draw(400), Some(drawn(ASS, 400)));
}

#[test]
fn a_wrong_time_between_others_is_passed_over() {
    let mut bench = Bench::selected(ASS);
    for millis in [0, 3_600_000, 400, 440] {
        bench.push(millis);
    }
    bench.run();
    assert_eq!(bench.pixels(400), Some(drawn(ASS, 400)));
}

#[test]
fn the_next_picture_to_draw_is_after_the_last_and_before_all_that_follow() {
    let next = |shown: Option<i64>, waiting: &[i64], last: Option<i64>| {
        let waiting: Vec<_> = waiting.iter().map(|&millis| ms(millis)).collect();
        next_time(shown.map(ms), &waiting, last.map(ms)).map(MediaTime::as_millis)
    };
    assert_eq!(next(None, &[], None), None);
    assert_eq!(next(Some(1), &[2], None), Some(1));
    assert_eq!(next(Some(1), &[2, 3], Some(1)), Some(2));
    assert_eq!(next(Some(1), &[2, 3], Some(2)), Some(3));
    assert_eq!(next(Some(1), &[2, 3], Some(3)), None);
    // Two pictures of one time.
    assert_eq!(next(None, &[2, 2], None), Some(2));
    // A wrong time on the screen, and one that waits.
    assert_eq!(next(Some(900), &[2, 3], None), Some(2));
    assert_eq!(next(Some(1), &[900, 2], Some(1)), Some(2));
    assert_eq!(next(None, &[2, 900, 3], Some(2)), Some(3));
}

#[test]
fn the_store_hears_what_is_shown_and_where() {
    let store = empty_store(3 * (OVERHEAD + 1));
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(SRT)));
    bench.send(SubtitleCommand::Delay(ms(9_000)));
    bench.seek(1);
    bench.push(9_000);
    bench.run();
    bench.store.push(MOV, made(0, None, b"m"));
    for millis in [0, 9_000, 5_000] {
        bench.store.push(SRT, made(millis, None, b"s"));
    }
    bench.store.push(SRT, made(6_000, None, b"t"));
    let mut out = Vec::new();
    bench.store.window(SRT, (ms(0), 0), ms(10_000), &mut out);
    let starts: Vec<_> = out.iter().map(|packet| packet.start.as_millis()).collect();
    // The playhead is the cue time, and the track that is not selected goes first.
    assert_eq!(starts, [0, 5_000, 6_000]);
    bench.store.window(MOV, (ms(0), 0), ms(10_000), &mut out);
    assert!(out.is_empty());
}

#[test]
fn a_line_that_cannot_be_decoded_is_passed_over() {
    let store = empty_store(STORE_LIMIT);
    describe(&store, MOV);
    // A `mov_text` sample has at least two bytes.
    store.push(MOV, made(100, Some(100), b"x"));
    // The first sample of the clip is an empty one.
    store.push(MOV, line(MOV, 1));
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(MOV)));
    assert!(bench.draw(400).is_some());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_bitmap_from_a_text_track_adds_nothing() {
    let decoder = koma_ffmpeg::SubtitleDecoder::open(&demuxer(SUBS_BITMAP_MKV), 1).unwrap();
    let source = SubtitleSource::Text(Box::new(decoder));
    let mut bench = odd(source, packets(SUBS_BITMAP_MKV, 1));
    bench.send(SubtitleCommand::Select(Some(ODD)));
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_line_without_times_shows_as_long_as_its_packet_or_five_seconds() {
    let ass = b"0,0,Default,,0,0,0,,plain".as_slice();
    for (track, data, duration, until) in [
        (SRT, b"plain".as_slice(), None, 5_100),
        (SRT, b"plain".as_slice(), Some(2_000), 2_100),
        (ASS, ass, None, 5_100),
        (ASS, ass, Some(2_000), 2_100),
    ] {
        let store = empty_store(STORE_LIMIT);
        describe(&store, track);
        store.push(track, made(100, duration, data));
        let mut bench = Bench::with(store);
        bench.send(SubtitleCommand::Select(Some(track)));
        assert!(bench.draw(100).is_some(), "{track:?} {duration:?}");
        assert!(bench.draw(until - 40).is_some(), "{track:?} {duration:?}");
        assert!(bench.draw(until + 40).is_none(), "{track:?} {duration:?}");
    }
}

#[test]
fn flushing_starts_the_text_decoders_of_the_track_anew() {
    let store = full_store();
    let mut sources = Sources::default();
    assert!(!sources.has_text(SRT));
    assert!(sources.get(&store, SRT, 0).is_some());
    assert!(sources.get(&store, MOV, 0).is_some() && sources.get(&store, ASS, 0).is_some());
    assert!(sources.has_text(SRT) && !sources.has_text(ASS) && !sources.has_text(ODD));
    // The decoder numbers its lines from 0 on.
    let order = |sources: &mut Sources, track| {
        let Some(SubtitleSource::Text(decoder)) = sources.get(&store, track, 0) else {
            panic!("a text track");
        };
        let packet = line(SRT, 0).packet;
        let subtitle = decoder.decode(&packet).unwrap().unwrap();
        let rect = subtitle.rects().next();
        let Some(koma_ffmpeg::SubtitleRect::Ass(line)) = rect else {
            panic!("an ASS line");
        };
        line[0]
    };
    assert_eq!(order(&mut sources, SRT), b'0');
    assert_eq!(order(&mut sources, SRT), b'1');
    // Another track, and one that is not decoded, leave it.
    sources.flush(ASS).unwrap();
    sources.flush(MOV).unwrap();
    assert_eq!(order(&mut sources, SRT), b'2');
    sources.flush(SRT).unwrap();
    assert_eq!(order(&mut sources, SRT), b'0');
}

#[test]
fn a_decoded_line_lasts_as_its_offsets_say() {
    let five = ms(5_000);
    assert_eq!(lasts(Some(ms(700)), ms(100), Some(ms(9))), ms(600));
    assert_eq!(lasts(None, ms(100), Some(ms(9))), ms(9));
    assert_eq!(lasts(None, ms(100), None), five);
}

#[test]
fn renumbering_replaces_only_the_read_order() {
    let line = b"0,0,Default,,0,0,0,,a, b";
    let renumbered = renumber(line, 17).unwrap();
    assert_eq!(renumbered, b"17,0,Default,,0,0,0,,a, b");
    assert_eq!(renumber(b",x", 3).unwrap(), b"3,x");
    assert_eq!(renumber(b"no comma", 3), None);
    assert_eq!(renumber(b"", 3), None);
}

/// A bench whose `ODD` track has this source and these packets.
fn odd(source: SubtitleSource, packets: Vec<Packet>) -> Bench {
    let store = full_store();
    store.describe(ODD, 0, source);
    for packet in packets {
        store.push(ODD, stored(packet));
    }
    Bench::with(store)
}

#[test]
fn a_canvas_that_cannot_be_made_fails_the_track_once() {
    let mut bench = Bench::selected(ASS);
    output(&mut bench, 20_000, 20);
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), [failed(ASS, PlaybackError::Failed)]);
    assert!(bench.draw(440).is_none());
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_new_output_size_retries_after_a_canvas_failure() {
    let mut bench = Bench::selected(ASS);
    output(&mut bench, 20_000, 20);
    assert!(bench.draw(400).is_none());
    bench.notes();
    output(&mut bench, 320, 240);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_some());
    // What was on the screen goes, and the second failure is not told.
    output(&mut bench, 20_000, 20);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert!(bench.take(400).is_none());
}

#[test]
fn switching_off_clears_a_picture_of_another_epoch_than_the_queue() {
    for command in [SubtitleCommand::Select(None), SubtitleCommand::Close] {
        let mut bench = Bench::selected(ASS);
        assert!(bench.draw(400).is_some());
        // The video thread has begun another epoch, and the picture before it is still on.
        bench.frames.restart(7);
        bench.send(command);
        bench.run();
        assert!(bench.take(400).is_none());
    }
}

#[test]
fn a_selection_right_after_a_close_still_clears_the_screen() {
    let mut bench = Bench::selected(ASS);
    assert!(bench.draw(400).is_some());
    // Both arrive before the thread has stepped, and without a film there is nothing to draw.
    bench.send(SubtitleCommand::Close);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench.run();
    assert!(bench.take(400).is_none());
}

#[test]
fn a_cue_goes_after_a_failure_that_drops_the_change_that_waits() {
    // Without the cue, and with the next one.
    for next in [900, 1_100] {
        let mut bench = Bench::selected(ASS);
        assert!(bench.draw(400).is_some());
        bench.push(next);
        bench.run();
        output(&mut bench, 20_000, 20);
        bench.run();
        assert!(bench.take(400).is_none(), "{next}");
    }
}

#[test]
fn a_renderer_that_cannot_be_made_or_resized_fails_the_track() {
    let mut bench = Bench::selected(ASS);
    output(&mut bench, u32::MAX, 240);
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), [failed(ASS, PlaybackError::Failed)]);
    bench.send(SubtitleCommand::Select(Some(SRT)));
    output(&mut bench, 320, 240);
    bench.run();
    assert!(bench.take(400).is_some());
    bench.notes();
    output(&mut bench, u32::MAX, 240);
    bench.run();
    let told = [failed(SRT, PlaybackError::Failed), SubtitleNote::Changed];
    assert_eq!(bench.notes(), told);
    assert!(bench.take(400).is_none());
}

#[test]
fn a_header_that_libass_refuses_fails_the_track_and_clears_the_last_one() {
    let header: Arc<[u8]> = vec![b' '; MAX_SCRIPT_BYTES + 1].into();
    let mut bench = odd(SubtitleSource::Ass(header), packets(SUBS_ASS_FONT_MKV, 1));
    bench.send(SubtitleCommand::Select(Some(SRT)));
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Select(Some(ODD)));
    bench.run();
    let told = [failed(ODD, PlaybackError::Failed), SubtitleNote::Changed];
    assert_eq!(bench.notes(), told);
    assert!(bench.take(400).is_none());
    // Another track draws again.
    bench.send(SubtitleCommand::Select(Some(SRT)));
    bench.run();
    assert!(bench.take(400).is_some());
}

#[test]
fn a_track_that_cannot_be_decoded_is_reported_once() {
    let source = SubtitleSource::Unsupported(PlaybackError::InvalidData);
    let mut bench = odd(source, packets(SUBS_ASS_FONT_MKV, 1));
    bench.send(SubtitleCommand::Select(Some(SRT)));
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Select(Some(ODD)));
    bench.run();
    let told = [
        failed(ODD, PlaybackError::InvalidData),
        SubtitleNote::Changed,
    ];
    assert_eq!(bench.notes(), told);
    assert!(bench.take(400).is_none(), "the last track is gone");
    output(&mut bench, 640, 480);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

/// A bitmap track: a 64 by 16 picture at (40, 180) from 0.2 to 0.8 s, then a 32 by 8 one at (100, 20) from 1.0 to
/// 1.8 s. In `SUBS_BITMAP_MKV` it is stream 1 as PGS, 2 as `VobSub` and 3 as DVB, each with a packet for every change.
const BITMAP: TrackId = TrackId(4);

/// The packets of a stream as the demux thread stores them.
fn part(clip: &[u8], stream: usize) -> Vec<StoredPacket> {
    packets(clip, stream).into_iter().map(stored).collect()
}

/// The `number`th PGS packet of the Matroska clip.
fn pgs(number: usize) -> StoredPacket {
    part(SUBS_BITMAP_MKV, 1).swap_remove(number)
}

/// The data of the first PGS packet, which shows the first picture, without the times and duration of its own.
fn bare(millis: i64) -> StoredPacket {
    made(millis, None, pgs(0).packet.data())
}

/// A store of `limit` bytes whose `BITMAP` track is decoded as `stream` of `clip`, with these packets.
fn bitmap_store(
    limit: usize,
    clip: &[u8],
    stream: usize,
    packets: Vec<StoredPacket>,
) -> Arc<SubtitleStore> {
    let store = empty_store(limit);
    let source = SubtitleSource::open(&demuxer(clip), stream);
    store.describe(BITMAP, 0, source);
    for packet in packets {
        store.push(BITMAP, packet);
    }
    store
}

/// A bench that shows the PGS track with these packets.
fn pgs_bench(packets: Vec<StoredPacket>) -> Bench {
    let mut bench = Bench::with(bitmap_store(STORE_LIMIT, SUBS_BITMAP_MKV, 1, packets));
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    bench
}

/// The PGS track with all its packets.
fn all_pgs() -> Bench {
    pgs_bench(part(SUBS_BITMAP_MKV, 1))
}

/// The box `(x, y, width, height)` around all pixels that show, on a canvas of `width` pixels a row.
fn bounds(pixels: &[u8], width: u32) -> Option<[u32; 4]> {
    let shown = pixels.chunks_exact(4).zip(0_u32..);
    let places = shown
        .filter(|(pixel, _)| pixel[3] > 0)
        .map(|(_, at)| (at % width, at / width));
    places
        .fold(None, |found: Option<[u32; 4]>, (x, y)| {
            let [left, top, right, bottom] = found.unwrap_or([x, y, x, y]);
            Some([left.min(x), top.min(y), right.max(x), bottom.max(y)])
        })
        .map(|[left, top, right, bottom]| [left, top, right - left + 1, bottom - top + 1])
}

/// Where the picture of the first cue lies on a canvas of 320 by 240.
const FIRST: [u32; 4] = [40, 180, 64, 16];
/// Where the picture of the second one lies.
const SECOND: [u32; 4] = [100, 20, 32, 8];

/// What shows with the picture at `millis`, as a box.
fn place(bench: &mut Bench, millis: i64) -> Option<[u32; 4]> {
    bench.pixels(millis).and_then(|pixels| bounds(&pixels, 320))
}

#[test]
fn pgs_vobsub_and_dvb_tracks_are_drawn_and_cleared() {
    for stream in 1..4 {
        let packets = part(SUBS_BITMAP_MKV, stream);
        let store = bitmap_store(STORE_LIMIT, SUBS_BITMAP_MKV, stream, packets);
        let mut bench = Bench::with(store);
        bench.send(SubtitleCommand::Select(Some(BITMAP)));
        let pixels = bench.draw(400).unwrap();
        let [x, y, width, height] = bounds(&pixels, 320).unwrap();
        assert!(x >= 40 && y >= 180, "{stream}: {x} {y}");
        assert!(
            x + width <= 104 && y + height <= 196,
            "{stream}: {width} {height}"
        );
        let middle = (188 * 320 + 72) * 4;
        let pixel = &pixels[middle..middle + 4];
        assert!(pixel.iter().all(|&part| part >= 230), "{stream}: {pixel:?}");
        // It goes at 0.8 s.
        bench.push(790);
        bench.push(810);
        bench.run();
        assert!(bench.take(790).is_some(), "{stream}");
        bench.run();
        assert!(bench.take(810).is_none(), "{stream}");
        assert_eq!(bench.notes(), [SubtitleNote::Changed], "{stream}");
    }
}

#[test]
fn a_display_set_in_several_packets_shows_at_its_presentation_time() {
    // The segment that ends the first display set is 10 ms later than the one that says when it shows.
    let packets = part(SUBS_PGS_SUP, 0);
    let mut bench = Bench::with(bitmap_store(STORE_LIMIT, SUBS_PGS_SUP, 0, packets));
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    for millis in [190, 200] {
        bench.push(millis);
    }
    bench.run();
    assert_eq!(place(&mut bench, 190), None);
    assert_eq!(place(&mut bench, 200), Some(FIRST));
    bench.push(790);
    bench.push(800);
    bench.run();
    assert_eq!(place(&mut bench, 790), Some(FIRST));
    bench.run();
    assert_eq!(place(&mut bench, 800), None);
}

#[test]
fn a_bitmap_cue_scales_with_the_output() {
    let mut bench = all_pgs();
    output(&mut bench, 640, 480);
    let [x, y, width, height] = bounds(&bench.draw(400).unwrap(), 640).unwrap();
    // Each edge is within one pixel: the sampling between pixels spreads a little.
    let edges = [x, y, x + width, y + height];
    for (found, wanted) in edges.into_iter().zip([80_u32, 360, 208, 392]) {
        assert!(found.abs_diff(wanted) <= 1, "{found} for {wanted}");
    }
}

#[test]
fn an_unchanged_bitmap_cue_is_published_once() {
    let mut bench = all_pgs();
    for millis in [300, 400, 500] {
        bench.push(millis);
    }
    bench.run();
    assert!(bench.canvases.has_room());
    assert!(bench.take(300).is_some() && bench.visible.fresh);
    for millis in [400, 500] {
        assert!(bench.take(millis).is_some() && !bench.visible.fresh);
    }
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_bitmap_is_not_drawn_without_room() {
    let mut bench = all_pgs();
    for millis in [0, 400, 900, 1_100] {
        bench.push(millis);
    }
    bench.run();
    assert!(!bench.canvases.has_room());
    assert_eq!(place(&mut bench, 1_100), Some(FIRST));
    bench.run();
    assert_eq!(place(&mut bench, 1_100), Some(SECOND));
}

#[test]
fn decoding_stops_shortly_after_the_last_upcoming_picture() {
    // The second cue starts at 4 s. One that was decoded and then moves is noticed, and another is not.
    for (picture, decoded) in [(2_999, false), (3_000, true)] {
        let packets = vec![pgs(0), pgs(1), moved(pgs(2), 3_000)];
        let mut bench = pgs_bench(packets);
        assert!(bench.draw(picture).is_none());
        bench.notes();
        bench.store.push(BITMAP, moved(pgs(2), 3_100));
        bench.run();
        let told = decoded.then_some(SubtitleNote::Changed);
        assert_eq!(bench.notes(), Vec::from_iter(told), "{picture}");
    }
}

#[test]
fn packets_from_sixty_seconds_before_the_picture_are_decoded() {
    for (picture, shown) in [(60_200, Some(FIRST)), (60_201, None)] {
        let mut bench = pgs_bench(vec![bare(200)]);
        bench.push(picture);
        bench.run();
        assert_eq!(place(&mut bench, picture), shown, "{picture}");
    }
}

#[test]
fn a_negative_delay_shows_a_later_bitmap_cue() {
    let packets = part(SUBS_PGS_SUP, 0);
    let packets = packets.into_iter().map(|packet| moved(packet, 2_000));
    let store = bitmap_store(STORE_LIMIT, SUBS_PGS_SUP, 0, packets.collect());
    let mut bench = Bench::with(store);
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    bench.send(SubtitleCommand::Delay(ms(-2_000)));
    bench.push(400);
    bench.push(900);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(FIRST));
    assert_eq!(place(&mut bench, 900), None);
}

#[test]
fn a_seek_back_rebuilds_the_bitmap() {
    let mut bench = all_pgs();
    let first = bench.draw(400).unwrap();
    bench.seek(1);
    bench.push(1_100);
    bench.run();
    assert_eq!(place(&mut bench, 1_100), Some(SECOND));
    bench.seek(2);
    assert_eq!(bench.draw(400), Some(first));
}

#[test]
fn a_delay_that_goes_back_decodes_the_window_again() {
    let mut bench = all_pgs();
    bench.push(1_100);
    bench.show(1_100);
    bench.run();
    assert_eq!(place(&mut bench, 1_100), Some(SECOND));
    bench.send(SubtitleCommand::Delay(ms(700)));
    bench.run();
    assert_eq!(place(&mut bench, 1_100), Some(FIRST));
}

#[test]
fn a_new_epoch_rebuilds_from_what_is_stored() {
    let limit = cost(&pgs(0).packet);
    let mut bench = Bench::with(bitmap_store(limit, SUBS_BITMAP_MKV, 1, vec![bare(200)]));
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    assert!(bench.draw(400).is_some());
    // The cue leaves the store for one that is nearer to the playhead, and only the decoded one is left.
    bench.store.set_playhead(0, ms(10_000));
    bench.store.push(BITMAP, pgs(1));
    bench.seek(1);
    assert!(bench.draw(500).is_none());
}

#[test]
fn a_bitmap_cue_that_is_over_still_ends_the_one_before() {
    // The first one has no end of its own, and the second one is over at 0.8 s.
    let over = made(200, Some(600), pgs(0).packet.data());
    let mut bench = pgs_bench(vec![bare(100), over]);
    assert!(bench.draw(5_000).is_none());
}

#[test]
fn a_damaged_bitmap_packet_is_skipped() {
    // The decoder gives nothing for the first of these, and an error for the second.
    let damaged = made(100, None, &[0x16, 0xff, 0xff, 1, 2, 3]);
    let refused = made(110, None, &[0x15, 0x00]);
    let decoder = koma_ffmpeg::SubtitleDecoder::open(&demuxer(SUBS_BITMAP_MKV), 1);
    assert!(decoder.unwrap().decode(&refused.packet).is_err());
    let mut bench = pgs_bench(vec![damaged, refused, pgs(0), pgs(1)]);
    bench.push(400);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(FIRST));
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_replaced_bitmap_packet_shows_only_at_its_new_start() {
    let mut bench = pgs_bench(vec![pgs(0), pgs(1)]);
    bench.push(400);
    bench.push(1_100);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(FIRST));
    assert_eq!(place(&mut bench, 1_100), None);
    bench.store.push(BITMAP, moved(pgs(0), 800));
    bench.store.push(BITMAP, moved(pgs(1), 800));
    bench.run();
    assert_eq!(place(&mut bench, 400), None);
    bench.run();
    assert_eq!(place(&mut bench, 1_100), Some(FIRST));
}

#[test]
fn a_replaced_bitmap_packet_is_redrawn_while_paused() {
    let mut bench = pgs_bench(vec![pgs(0), pgs(1)]);
    bench.push(400);
    bench.show(400);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(FIRST));
    bench.notes();
    // The new start is after the picture, so only the change of the packet asks for a redraw.
    bench.store.push(BITMAP, moved(pgs(0), 800));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(place(&mut bench, 400), None);
}

#[test]
fn a_bitmap_packet_read_again_is_not_decoded_again() {
    let limit = cost(&pgs(0).packet);
    let mut bench = Bench::with(bitmap_store(limit, SUBS_BITMAP_MKV, 1, vec![pgs(0)]));
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.store.set_playhead(0, ms(10_000));
    bench.store.push(BITMAP, pgs(1));
    bench.store.set_playhead(0, ms(0));
    assert!(bench.store.push(BITMAP, pgs(0)));
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_bitmap_packet_behind_those_decoded_is_decoded_too() {
    let mut bench = pgs_bench(vec![pgs(2), pgs(3)]);
    bench.push(400);
    bench.show(400);
    bench.run();
    assert_eq!(place(&mut bench, 400), None);
    bench.notes();
    bench.store.push(BITMAP, pgs(0));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(place(&mut bench, 400), Some(FIRST));
}

#[test]
fn a_bitmap_packet_at_the_start_of_the_last_one_decoded_is_read_in_order() {
    let mut bench = pgs_bench(vec![pgs(2)]);
    assert!(bench.draw(400).is_none());
    bench.notes();
    // It is next in the store, so nothing is decoded again, and it starts after the picture.
    bench.store.push(BITMAP, moved(pgs(3), -800));
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_window_that_comes_back_gets_the_cue_of_the_picture_it_is_paused_on() {
    // Its cue starts at 20 s, further past the picture on the screen than is decoded.
    let mut bench = pgs_bench(vec![moved(pgs(0), 19_800)]);
    bench.push(400);
    bench.show(400);
    bench.push(20_100);
    bench.run();
    assert_eq!(place(&mut bench, 20_100), None);
    bench.notes();
    bench.show(20_100);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(place(&mut bench, 20_100), Some(FIRST));
}

#[test]
fn a_redraw_keeps_the_cue_that_has_ended_further_ahead() {
    let limit = cost(&pgs(0).packet);
    let mut bench = Bench::with(bitmap_store(limit, SUBS_BITMAP_MKV, 1, vec![pgs(0)]));
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    bench.push(400);
    bench.show(400);
    bench.push(900);
    bench.run();
    // Its packet leaves the store, so only what is decoded can show it.
    bench.store.set_playhead(0, ms(60_800));
    bench.store.push(BITMAP, moved(pgs(1), 60_000));
    output(&mut bench, 640, 480);
    bench.run();
    let canvas = bench.take(400).unwrap();
    assert_eq!(canvas.width(), 640);
    assert!(canvas.dirty().is_some());
}

#[test]
fn a_jump_past_the_look_back_decodes_from_the_window_as_a_seek_does() {
    // As after a long time in a hidden window. The cue has no end, and starts 70 s before the second picture.
    let store = bitmap_store(STORE_LIMIT, SUBS_BITMAP_MKV, 1, vec![bare(20_000)]);
    let mut sources = Sources::default();
    let mut bitmaps = Bitmaps::default();
    for at in [400, 90_000] {
        let supply = Supply {
            track: BITMAP,
            store: &store,
            sources: &mut sources,
            epoch: 0,
            at: ms(at),
            latest: ms(at),
            drawn: None,
        };
        bitmaps.supply(supply).unwrap();
    }
    assert!(bitmaps.timeline.active(ms(90_000)).is_none());
}

#[test]
fn a_wrong_time_decodes_at_most_ten_seconds_past_the_picture() {
    // To 10 s past the picture, and the 1 s that every window has.
    for (start, decoded) in [(11_400, true), (11_401, false)] {
        let packets = vec![moved(pgs(0), start - 200)];
        let store = bitmap_store(STORE_LIMIT, SUBS_BITMAP_MKV, 1, packets);
        let mut sources = Sources::default();
        let mut bitmaps = Bitmaps::default();
        let supply = Supply {
            track: BITMAP,
            store: &store,
            sources: &mut sources,
            epoch: 0,
            at: ms(400),
            latest: ms(3_600_000),
            drawn: None,
        };
        bitmaps.supply(supply).unwrap();
        let shows = bitmaps.timeline.active(ms(start)).is_some();
        assert_eq!(shows, decoded, "{start}");
    }
}

#[test]
fn a_bitmap_packet_from_before_the_window_is_left() {
    let mut bench = pgs_bench(vec![moved(pgs(2), 69_000)]);
    assert!(bench.draw(70_100).is_some());
    bench.notes();
    bench.store.push(BITMAP, pgs(0));
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_late_bitmap_cue_is_drawn_while_paused() {
    let mut bench = pgs_bench(Vec::new());
    bench.push(200);
    bench.show(200);
    bench.run();
    assert_eq!(place(&mut bench, 200), None);
    bench.notes();
    // It starts with the picture.
    bench.store.push(BITMAP, pgs(0));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(place(&mut bench, 200), Some(FIRST));
    // One that starts later changes nothing that was drawn.
    bench.store.push(BITMAP, pgs(2));
    bench.run();
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_late_bitmap_cue_is_judged_by_the_cue_time() {
    let mut bench = pgs_bench(Vec::new());
    bench.send(SubtitleCommand::Delay(ms(500)));
    assert!(bench.draw(900).is_none());
    bench.notes();
    bench.store.push(BITMAP, bare(500));
    bench.run();
    assert_eq!(bench.notes(), []);
    bench.seek(1);
    assert!(bench.draw(900).is_none());
    bench.notes();
    bench.store.push(BITMAP, pgs(0));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_bitmap_track_selected_again_starts_afresh() {
    let mut bench = all_pgs();
    let first = bench.draw(400);
    bench.send(SubtitleCommand::Select(None));
    bench.run();
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    bench.run();
    assert_eq!(bench.pixels(400), first);
}

#[test]
fn a_bitmap_canvas_that_cannot_be_made_fails_the_track() {
    let mut bench = all_pgs();
    output(&mut bench, 20_000, 20);
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), [failed(BITMAP, PlaybackError::Failed)]);
}

#[test]
fn an_empty_output_draws_no_bitmap() {
    let mut bench = all_pgs();
    output(&mut bench, 0, 0);
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), []);
}

#[test]
fn a_track_follows_the_kind_of_the_part_on_the_screen() {
    let parts = [
        (path("first"), info(SUBS_ASS_FONT_MKV)),
        (path("second"), info(SUBS_ASS_FONT_MKV)),
    ];
    let film = Arc::new(playable(&parts, &[]).unwrap());
    let store = empty_store(STORE_LIMIT);
    let ass = SubtitleSource::open(&demuxer(SUBS_ASS_FONT_MKV), 1);
    store.describe(BITMAP, 0, ass);
    let bitmap = SubtitleSource::open(&demuxer(SUBS_BITMAP_MKV), 1);
    store.describe(BITMAP, 1, bitmap);
    store.push(BITMAP, line(ASS, 0));
    for number in [0, 1] {
        let mut packet = moved(pgs(number), 2_000);
        packet.segment = 1;
        store.push(BITMAP, packet);
    }
    let mut bench = Bench::with(store.clone());
    bench.send(SubtitleCommand::Film {
        number: 1,
        playable: film,
        store,
    });
    bench.send(SubtitleCommand::Select(Some(BITMAP)));
    bench.push(400);
    bench.show(400);
    bench.run();
    let text = place(&mut bench, 400).unwrap();
    assert_ne!(text, FIRST);
    bench.push(2_400);
    bench.show(2_400);
    bench.run();
    assert_eq!(place(&mut bench, 2_400), Some(FIRST));
    // And back to the lines.
    bench.seek(1);
    bench.push(400);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(text));
}

#[test]
fn a_picture_stamped_far_ahead_does_not_lose_the_bitmap() {
    let mut bench = pgs_bench(vec![pgs(2), pgs(3)]);
    bench.push(0);
    bench.push(3_600_000);
    bench.run();
    // A packet that comes now is decoded for the wrong time, which forgets the cue as long over.
    bench.store.push(BITMAP, pgs(0));
    bench.run();
    // The pictures are dropped because their times are wrong, and right ones follow.
    bench.frames.clear();
    bench.push(400);
    bench.run();
    assert_eq!(place(&mut bench, 400), Some(FIRST));
}

#[test]
fn flushing_starts_the_bitmap_decoders_of_the_track_anew() {
    let store = bitmap_store(STORE_LIMIT, SUBS_PGS_SUP, 0, Vec::new());
    let mut sources = Sources::default();
    // The segments of the first display set; the last one ends it.
    let mut first_set = part(SUBS_PGS_SUP, 0);
    first_set.truncate(5);
    let mut pictures = |other: Option<TrackId>| {
        let mut shown = 0;
        for (number, segment) in first_set.iter().enumerate() {
            if let (4, Some(track)) = (number, other) {
                sources.flush(track).unwrap();
            }
            let Some(SubtitleSource::Bitmap(decoder)) = sources.get(&store, BITMAP, 0) else {
                panic!("a bitmap track");
            };
            let subtitle = decoder.decode(&segment.packet).unwrap();
            shown += subtitle.map_or(0, |subtitle| subtitle.rects().count());
        }
        shown
    };
    assert_eq!(pictures(Some(SRT)), 1);
    // The decoder forgets the segments before the last one.
    assert_eq!(pictures(Some(BITMAP)), 0);
}

/// The sidecar track of a film; no clip has a track of this number.
const SIDE: TrackId = TrackId(20);

/// An SRT file with one line, from 0.2 to 0.8 s.
fn srt(line: &str) -> Vec<u8> {
    format!("1\n00:00:00,200 --> 00:00:00,800\n{line}\n").into_bytes()
}

/// The SRT file, filled up with spaces to `length` bytes.
fn padded(length: usize) -> Vec<u8> {
    let mut file = SUBS_SRT.to_vec();
    file.resize(length, b' ');
    file
}

/// A source that claims more bytes than the room it was given holds: the SRT file, filled up with spaces.
struct Greedy;

impl RandomAccess for Greedy {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if offset > 0 {
            return Ok(0);
        }
        buf.fill(b' ');
        buf[..SUBS_SRT.len()].copy_from_slice(SUBS_SRT);
        Ok(usize::MAX)
    }

    fn size(&self) -> Option<u64> {
        None
    }
}

/// An SRT file that does not end, with the size it says. One that says a size cannot be read.
struct Endless(Option<u64>);

impl RandomAccess for Endless {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if self.0.is_some() {
            return Err(SourceError::TimedOut);
        }
        buf.fill(b' ');
        if offset == 0 {
            buf[..SUBS_SRT.len()].copy_from_slice(SUBS_SRT);
        }
        Ok(buf.len())
    }

    fn size(&self) -> Option<u64> {
        self.0
    }
}

/// A read that is interrupted after the first line of the SRT file.
struct CutOff(MemoryRandomAccess, Interrupt);

impl RandomAccess for CutOff {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        let read = self.0.read_at(offset, buf)?;
        if offset >= 49 {
            self.1.trigger();
        }
        Ok(read)
    }

    fn size(&self) -> Option<u64> {
        self.0.size()
    }
}

/// The ASS file with green letters, and this `YCbCr Matrix`.
fn green(matrix: &str) -> Vec<u8> {
    let script = str::from_utf8(SUBS_ASS).unwrap();
    let script = script.replace("&H00FFFFFF", "&H0000FF00");
    let header = format!("YCbCr Matrix: {matrix}");
    script.replace("YCbCr Matrix: None", &header).into_bytes()
}

/// What the file called `name` beside the film holds.
fn contents(name: &str) -> Option<Vec<u8>> {
    Some(match name {
        "a.srt" | "broken.srt" | "slow.srt" => SUBS_SRT.to_vec(),
        "green.ass" => green("None"),
        "green601.ass" => green("TV.601"),
        "a.vtt" => SUBS_WEBVTT.to_vec(),
        "a.ass" | "dir.d/a.SSA" => SUBS_ASS.to_vec(),
        "a.ttml" => SUBS_TTML.to_vec(),
        "a.sub" => SUBS_MICRODVD.to_vec(),
        "cp1251.srt" => SUBS_CP1251.to_vec(),
        "utf8.srt" => srt("Привет"),
        "latin.srt" => srt("Ïðèâåò"),
        "full.srt" => padded(MAX_TEXT_BYTES),
        "big.srt" => padded(MAX_TEXT_BYTES + 1),
        "junk.ass" | "junk.srt" | "a.txt" | "dir.srt/a" => b"not a subtitle file".to_vec(),
        _ => return None,
    })
}

/// The files beside the film; `opened` counts how often one is asked for. Each read gives a few bytes only.
fn files(opened: Arc<AtomicUsize>) -> Opener {
    Arc::new(move |path, interrupt| {
        let first = opened.fetch_add(1, Ordering::Relaxed) == 0;
        match path.path() {
            "greedy.srt" => return Ok(Box::new(Greedy) as Box<dyn RandomAccess>),
            "endless.srt" => return Ok(Box::new(Endless(None))),
            // It says how large it is, and a read would fail.
            "huge.srt" => return Ok(Box::new(Endless(Some(MAX_TEXT_BYTES as u64 + 1)))),
            "slow.srt" if first => {
                let source = MemoryRandomAccess::new(SUBS_SRT.to_vec(), interrupt.clone())
                    .with_max_read(NonZeroUsize::new(7).unwrap());
                return Ok(Box::new(CutOff(source, interrupt)));
            }
            _ => {}
        }
        let data = contents(path.path()).ok_or(SourceError::NotFound)?;
        let source = MemoryRandomAccess::new(data, interrupt);
        let source = match path.path() {
            "broken.srt" => source.failing_at(10, SourceError::TimedOut),
            "full.srt" | "big.srt" => source,
            _ => source.with_max_read(NonZeroUsize::new(7).unwrap()),
        };
        Ok(Box::new(source) as Box<dyn RandomAccess>)
    })
}

/// A film with the sidecar called `name`, whose own times do not start at zero.
fn beside(name: &str) -> Arc<Playable> {
    let segment = Segment {
        location: path("film"),
        start: ms(500),
        end: ms(2_500),
    };
    let track = Track {
        id: SIDE,
        kind: TrackKind::Subtitle,
        language: None,
        title: None,
        default: false,
        forced: false,
        hearing_impaired: false,
        source: TrackSource::Sidecar(path(name)),
    };
    Arc::new(Playable::new(vec![segment], Vec::new(), vec![track]).unwrap())
}

/// A bench whose film has the sidecar called `name`, which is not selected yet.
fn with_sidecar(name: &str) -> Bench {
    let mut bench = Bench::new();
    let store = bench.store.clone();
    bench.send(SubtitleCommand::Film {
        number: 1,
        playable: beside(name),
        store,
    });
    bench
}

/// A bench that shows the sidecar called `name`.
fn sidecar(name: &str) -> Bench {
    let mut bench = with_sidecar(name);
    bench.send(SubtitleCommand::Select(Some(SIDE)));
    bench
}

/// What the two lines of a sidecar look like, each at its time, with nothing between them.
fn two_lines(bench: &mut Bench) -> (Vec<u8>, Vec<u8>) {
    let first = bench.draw(400).unwrap();
    assert!(bench.draw(900).is_none());
    let second = bench.draw(1_400).unwrap();
    assert_ne!(first, second);
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.opened.load(Ordering::Relaxed), 1);
    (first, second)
}

#[test]
fn an_srt_sidecar_is_written_with_the_viewers_style() {
    let (first, _) = two_lines(&mut sidecar("a.srt"));
    assert!(has(&first, WHITE) && !has(&first, YELLOW));
    let mut bench = with_sidecar("a.srt");
    bench.send(style(SubtitleColour::Yellow));
    bench.send(SubtitleCommand::Select(Some(SIDE)));
    let yellow = bench.draw(400).unwrap();
    assert!(has(&yellow, YELLOW) && !has(&yellow, WHITE));
}

#[test]
fn a_webvtt_sidecar_is_written_as_the_srt_one() {
    let expected = two_lines(&mut sidecar("a.srt"));
    assert_eq!(two_lines(&mut sidecar("a.vtt")), expected);
}

#[test]
fn a_ttml_sidecar_is_written_as_the_srt_one() {
    let expected = two_lines(&mut sidecar("a.srt"));
    assert_eq!(two_lines(&mut sidecar("a.ttml")), expected);
}

#[test]
fn a_microdvd_sidecar_takes_the_frame_rate_of_the_video() {
    let expected = two_lines(&mut sidecar("a.srt"));
    let mut bench = sidecar("a.sub");
    let video = VideoGeometry {
        frame_rate: Some(25.0),
        ..geometry(320, 240)
    };
    bench.store.set_video(0, MediaTime::ZERO, video);
    assert_eq!(two_lines(&mut bench), expected);
    // Without a rate the frame numbers say nothing.
    let mut bench = sidecar("a.sub");
    assert!(bench.draw(400).is_none());
    let told = [
        failed(SIDE, PlaybackError::InvalidData),
        SubtitleNote::Changed,
    ];
    assert_eq!(bench.notes(), told);
}

#[test]
fn an_ass_sidecar_keeps_its_own_style() {
    let written = two_lines(&mut sidecar("a.srt"));
    let own = two_lines(&mut sidecar("a.ass"));
    assert_ne!(own, written);
    assert_eq!(two_lines(&mut sidecar("dir.d/a.SSA")), own);
}

#[test]
fn a_cp1251_sidecar_is_decoded() {
    let draw = |name| {
        let mut bench = sidecar(name);
        let pixels = bench.draw(400).unwrap();
        assert_eq!(bench.notes(), [SubtitleNote::Changed], "{name}");
        pixels
    };
    let decoded = draw("cp1251.srt");
    assert_eq!(decoded, draw("utf8.srt"));
    assert_ne!(decoded, draw("latin.srt"));
}

#[test]
fn a_missing_sidecar_fails_only_its_track() {
    let mut bench = with_sidecar("gone.srt");
    bench.send(SubtitleCommand::Select(Some(ASS)));
    assert!(bench.draw(400).is_some());
    bench.notes();
    bench.send(SubtitleCommand::Select(Some(SIDE)));
    bench.run();
    let missing = PlaybackError::Source(SourceError::NotFound);
    let told = [failed(SIDE, missing), SubtitleNote::Changed];
    assert_eq!(bench.notes(), told);
    assert!(bench.take(400).is_none(), "the last track is gone");
    // It is not asked for again.
    output(&mut bench, 640, 480);
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.opened.load(Ordering::Relaxed), 1);
    bench.send(SubtitleCommand::Select(Some(ASS)));
    bench.run();
    assert!(bench.take(400).is_some());
}

#[test]
fn a_sidecar_that_cannot_be_used_is_told() {
    let timed_out = PlaybackError::Source(SourceError::TimedOut);
    for (name, error) in [
        ("broken.srt", timed_out),
        ("junk.srt", PlaybackError::InvalidData),
        ("junk.ass", PlaybackError::InvalidData),
        ("a.txt", PlaybackError::UnsupportedCodec),
        ("dir.srt/a", PlaybackError::UnsupportedCodec),
    ] {
        let mut bench = sidecar(name);
        assert!(bench.draw(400).is_none());
        let told = [failed(SIDE, error), SubtitleNote::Changed];
        assert_eq!(bench.notes(), told, "{name}");
    }
}

#[test]
fn a_too_large_sidecar_is_invalid() {
    let mut bench = sidecar("full.srt");
    assert!(bench.draw(400).is_some());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    let mut bench = sidecar("big.srt");
    assert!(bench.draw(400).is_none());
    let told = [
        failed(SIDE, PlaybackError::InvalidData),
        SubtitleNote::Changed,
    ];
    assert_eq!(bench.notes(), told);
}

#[test]
fn an_interrupted_sidecar_is_read_again() {
    let mut bench = with_sidecar("a.srt");
    bench.send(SubtitleCommand::Select(Some(ASS)));
    let last = bench.draw(400);
    bench.notes();
    bench.send(SubtitleCommand::Select(Some(SIDE)));
    bench.interrupt.trigger();
    bench.run();
    // Nothing is told, and what was on the screen stays until the file is read.
    assert_eq!(bench.notes(), []);
    assert_eq!(bench.pixels(400), last);
    bench.interrupt.clear();
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.pixels(400), sidecar("a.srt").draw(400));
    assert_eq!(bench.opened.load(Ordering::Relaxed), 2);
}

#[test]
fn a_style_change_rewrites_a_sidecar() {
    let opened = |bench: &Bench| bench.opened.load(Ordering::Relaxed);
    let mut bench = sidecar("a.srt");
    let white = bench.draw(400).unwrap();
    // A delay reads nothing.
    bench.send(SubtitleCommand::Delay(MediaTime::ZERO));
    bench.run();
    assert_eq!(opened(&bench), 1);
    bench.notes();
    bench.send(style(SubtitleColour::Yellow));
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    let yellow = bench.pixels(400).unwrap();
    assert!(has(&yellow, YELLOW) && !has(&yellow, WHITE));
    assert_ne!(yellow, white);
    assert_eq!(opened(&bench), 2);
    // ASS has styles of its own, and its file is not read again.
    for name in ["a.ass", "dir.d/a.SSA"] {
        let mut bench = sidecar(name);
        let own = bench.draw(400).unwrap();
        bench.send(style(SubtitleColour::Yellow));
        bench.run();
        assert_eq!(bench.pixels(400), Some(own), "{name}");
        assert_eq!(opened(&bench), 1, "{name}");
    }
}

#[test]
fn a_source_that_claims_too_many_bytes_is_cut_to_its_room() {
    let mut bench = sidecar("greedy.srt");
    assert!(bench.draw(400).is_some());
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
}

#[test]
fn a_sidecar_that_is_too_large_is_refused_by_its_size_or_while_it_is_read() {
    for name in ["huge.srt", "endless.srt"] {
        let mut bench = sidecar(name);
        assert!(bench.draw(400).is_none(), "{name}");
        let told = [
            failed(SIDE, PlaybackError::InvalidData),
            SubtitleNote::Changed,
        ];
        assert_eq!(bench.notes(), told, "{name}");
    }
}

#[test]
fn a_part_of_a_sidecar_is_never_shown() {
    let mut bench = sidecar("slow.srt");
    // The first line is read when the interrupt comes.
    assert!(bench.draw(400).is_none());
    assert_eq!(bench.notes(), []);
    bench.interrupt.clear();
    bench.run();
    assert_eq!(bench.notes(), [SubtitleNote::Changed]);
    assert_eq!(bench.pixels(400), sidecar("a.srt").draw(400));
    assert!(bench.draw(900).is_none());
    assert!(bench.draw(1_400).is_some());
    assert_eq!(bench.opened.load(Ordering::Relaxed), 2);
}

#[test]
fn an_ass_sidecar_has_the_colours_its_matrix_gives() {
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let draw = |name| sidecar(name).draw(400).unwrap();
    // The video is BT.709; a script made for BT.601 has its colours changed as the old renderers did.
    assert!(has(&draw("green.ass"), GREEN));
    let changed = draw("green601.ass");
    assert!(!has(&changed, GREEN) && changed != draw("green.ass"));
}
