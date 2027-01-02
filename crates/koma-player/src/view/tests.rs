use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use koma_core::{Command, MediaTime};
use koma_render::SharedGpu;

use super::*;
use crate::player::VideoConfig;
use crate::player::tests::{Bench, OneThread, open, subtitle};
use crate::test_media::shared_gpu;
use crate::worker::lock;

const SIZE: (u32, u32) = (160, 120);
const OTHER_SIZE: (u32, u32) = (96, 128);
const AMBIENT: f32 = 0.7;

/// The renderer that these tests share: compiling its pipelines takes seconds on a software adapter.
static RENDERER: Mutex<Option<Renderer>> = Mutex::new(None);

/// A view and a player on the test device.
struct Stage {
    view: VideoView,
    bench: Bench,
    gpu: MutexGuard<'static, SharedGpu>,
}

impl Stage {
    /// With a player that puts pictures and subtitles into upload buffers when `staged`.
    fn with(staged: bool) -> Self {
        let gpu = shared_gpu();
        let staging_device = staged.then(|| gpu.device.clone());
        let mut view = VideoView::new(gpu.device.clone(), gpu.queue.clone(), AMBIENT);
        let shared = lock(&RENDERER).take();
        view.set_renderer(shared.unwrap_or_else(|| Renderer::new(&gpu.device)));
        Self {
            view,
            bench: player(staging_device),
            gpu,
        }
    }

    fn new() -> Self {
        Self::with(false)
    }

    /// One that has drawn the paused film `name` at `at`, with the subtitles drawn for the size.
    fn showing(name: &str, at: i64) -> (Self, wgpu::Texture) {
        let mut stage = Self::new();
        let texture = stage.show(name, at);
        (stage, texture)
    }

    /// Starts a film, paused, and draws until its subtitles have the size of the picture.
    fn show(&mut self, name: &str, at: i64) -> wgpu::Texture {
        self.view.film((1, 1));
        self.bench.command(open(name, at, true));
        let texture = self.draw(SIZE).texture.expect("a first texture");
        self.draw(SIZE);
        texture
    }

    /// Draws, and lets the player's threads do what follows.
    fn draw(&mut self, size: (u32, u32)) -> Drawn {
        let at = self.bench.at();
        let drawn = self.view.draw(&mut self.bench.player, size, at);
        self.bench.settle();
        drawn
    }

    fn command(&mut self, command: Command) {
        self.bench.command(command);
    }

    fn seek(&mut self, millis: i64) {
        self.command(Command::Seek(MediaTime::from_millis(millis).unwrap()));
    }

    fn pixels(&self, texture: &wgpu::Texture) -> Vec<u8> {
        read(&self.gpu, texture)
    }

    fn has_subtitles(&self) -> bool {
        self.view.renderer.as_ref().unwrap().has_subtitles()
    }

    /// From now on the shown picture is a hardware one, and drawing it goes to [`fake_draw`].
    fn fake_hardware(&mut self) {
        self.bench.fake_surface();
        self.view.draw_gpu = fake_draw;
        CALLS.with_borrow_mut(Vec::clear);
        REFUSE.set(None);
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if let Some(mut renderer) = self.view.renderer.take() {
            renderer.forget_film();
            *lock(&RENDERER) = Some(renderer);
        }
    }
}

fn player(staging_device: Option<wgpu::Device>) -> Bench {
    let video = VideoConfig {
        hardware: None,
        staging_device,
    };
    Bench::on(OneThread::default(), video).unwrap()
}

/// The bytes of an `Rgba8Unorm` texture, row after row without padding.
fn read(gpu: &SharedGpu, texture: &wgpu::Texture) -> Vec<u8> {
    let row = texture.width() * 4;
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded) * u64::from(texture.height()),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(padded),
        rows_per_image: None,
    };
    let to = wgpu::TexelCopyBufferInfo {
        buffer: &buffer,
        layout,
    };
    encoder.copy_texture_to_buffer(texture.as_image_copy(), to, texture.size());
    gpu.queue.submit([encoder.finish()]);
    let (tell, mapped) = mpsc::channel();
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        tell.send(result).unwrap();
    });
    poll(gpu);
    mapped
        .recv_timeout(Duration::from_mins(1))
        .unwrap()
        .unwrap();
    let bytes = slice.get_mapped_range().unwrap();
    let rows = bytes.chunks(padded as usize);
    rows.flat_map(|line| &line[..row as usize])
        .copied()
        .collect()
}

fn poll(gpu: &SharedGpu) {
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}

fn is_black(pixels: &[u8]) -> bool {
    pixels.chunks(4).all(|pixel| pixel[..3] == [0, 0, 0])
}

/// One call of [`fake_draw`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Call {
    sample_aspect: (u32, u32),
    ambient: f32,
    subtitles: bool,
}

thread_local! {
    static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    /// What [`fake_draw`] fails with.
    static REFUSE: Cell<Option<RenderError>> = const { Cell::new(None) };
}

/// Draws nothing. A refusal takes the subtitles off, as a failed draw does with staged ones.
fn fake_draw(
    renderer: &mut Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    frame: &GpuFrame<'_>,
    _: &wgpu::Texture,
    output: Output<'_>,
) -> Result<wgpu::SubmissionIndex, RenderError> {
    CALLS.with_borrow_mut(|calls| {
        calls.push(Call {
            sample_aspect: frame.sample_aspect,
            ambient: output.ambient,
            subtitles: renderer.has_subtitles(),
        });
    });
    if let Some(error) = REFUSE.get() {
        renderer.set_subtitles(device, queue, None)?;
        return Err(error);
    }
    Ok(queue.submit([]))
}

fn calls() -> Vec<Call> {
    CALLS.with_borrow(Clone::clone)
}

#[test]
fn the_first_picture_is_drawn() {
    let mut stage = Stage::new();
    stage.view.film((1, 1));
    stage.command(open("mp4", 0, true));
    let drawn = stage.draw(SIZE);
    assert_eq!(drawn.error, None);
    assert!(!drawn.again);
    let texture = drawn.texture.unwrap();
    assert_eq!((texture.width(), texture.height()), SIZE);
    assert!(!is_black(&stage.pixels(&texture)));
}

#[test]
fn nothing_new_draws_nothing() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    stage.fake_hardware();
    let drawn = stage.draw(SIZE);
    assert!(drawn.texture.is_none());
    assert_eq!(calls(), []);
}

#[test]
fn a_new_picture_is_drawn_into_the_same_texture() {
    let (mut stage, texture) = Stage::showing("mp4", 0);
    let before = stage.pixels(&texture);
    stage.seek(1_000);
    assert!(stage.draw(SIZE).texture.is_none());
    assert_ne!(stage.pixels(&texture), before);
}

#[test]
fn a_picture_that_is_gone_leaves_the_last_one() {
    let (mut stage, texture) = Stage::showing("mp4", 0);
    let before = stage.pixels(&texture);
    stage.command(Command::Stop);
    assert_eq!(stage.draw(SIZE).error, None);
    assert_eq!(stage.pixels(&texture), before);
}

#[test]
fn a_picture_gone_after_a_hardware_draw_leaves_the_last_one() {
    let (mut stage, texture) = Stage::showing("mp4", 0);
    let before = stage.pixels(&texture);
    // A hardware draw leaves the renderer without an uploaded picture, as forgetting does.
    stage.view.renderer.as_mut().unwrap().forget_film();
    stage.command(Command::Stop);
    assert!(stage.draw(SIZE).texture.is_none());
    assert_eq!(stage.pixels(&texture), before);
    // Nor is another size drawn without a picture.
    assert!(stage.draw(OTHER_SIZE).texture.is_none());
}

#[test]
fn other_subtitles_alone_are_drawn() {
    let (mut stage, texture) = Stage::showing("bitmap", 400);
    assert!(stage.has_subtitles());
    let with = stage.pixels(&texture);
    stage.command(subtitle(None));
    assert!(stage.draw(SIZE).texture.is_none());
    assert!(!stage.has_subtitles());
    assert_ne!(stage.pixels(&texture), with);
}

#[test]
fn another_size_gives_another_texture_with_the_picture() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    let texture = stage.draw(OTHER_SIZE).texture.unwrap();
    assert_eq!((texture.width(), texture.height()), OTHER_SIZE);
    assert!(!is_black(&stage.pixels(&texture)));
}

#[test]
fn a_texture_is_shown_only_when_it_has_been_drawn_into() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    stage.fake_hardware();
    REFUSE.set(Some(RenderError::HardwareImport));
    let drawn = stage.draw(OTHER_SIZE);
    assert_eq!(drawn.error, Some(RenderError::HardwareImport));
    assert!(drawn.texture.is_none());
    REFUSE.set(None);
    let texture = stage.draw(OTHER_SIZE).texture.unwrap();
    assert_eq!((texture.width(), texture.height()), OTHER_SIZE);
    assert!(stage.draw(OTHER_SIZE).texture.is_none());
}

#[test]
fn a_size_of_zero_draws_nothing() {
    let mut stage = Stage::new();
    stage.view.film((1, 1));
    stage.view.set_playing(true);
    stage.command(open("mp4", 0, true));
    for size in [(0, 120), (160, 0)] {
        let drawn = stage.draw(size);
        assert!(drawn.texture.is_none());
        assert!(!drawn.again);
    }
    // The picture was not taken meanwhile.
    assert!(stage.draw(SIZE).texture.is_some());
}

#[test]
fn nothing_is_drawn_without_a_film() {
    let mut stage = Stage::new();
    stage.view.set_playing(true);
    stage.command(open("mp4", 0, true));
    let renderer = stage.view.renderer.take();
    let drawn = stage.draw(SIZE);
    assert!(drawn.texture.is_none());
    assert!(!drawn.again);
    assert!(stage.view.renderer.is_none(), "no pipelines for nothing");
    stage.view.renderer = renderer;
}

#[test]
fn a_closed_film_leaves_no_picture_in_the_player() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    stage.view.forget_film();
    stage.command(Command::Stop);
    assert!(stage.bench.shows_a_picture());
    assert!(stage.draw(SIZE).texture.is_none());
    assert!(!stage.bench.shows_a_picture());
}

#[test]
fn a_closed_film_is_asked_for_again_while_the_pictures_are_in_use() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    // A hardware picture that the GPU may still read: it does not go while the queue is in use.
    stage.fake_hardware();
    stage.draw(OTHER_SIZE);
    stage.view.forget_film();
    stage.command(Command::Stop);
    // With a film still there, the draw below would wait for the lock that this thread holds, and never end.
    assert!(stage.view.film.is_none());
    let frames = stage.bench.frames();
    let held = frames.hold();
    let at = stage.bench.at();
    assert!(stage.view.draw(&mut stage.bench.player, SIZE, at).again);
    assert!(stage.bench.shows_a_picture());
    drop(held);
    assert!(!stage.draw(SIZE).again);
    assert!(!stage.bench.shows_a_picture());
}

#[test]
fn an_old_picture_does_not_show_in_the_next_film() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    stage.view.film((1, 1));
    // The player still has the film before.
    for size in [SIZE, OTHER_SIZE] {
        let drawn = stage.draw(size);
        assert!(drawn.texture.is_none());
        assert!(!drawn.again);
    }
    stage.view.set_playing(true);
    assert!(stage.draw(SIZE).again);
    stage.command(open("ass", 0, true));
    let texture = stage.draw(SIZE).texture.unwrap();
    assert!(!is_black(&stage.pixels(&texture)));
}

#[test]
fn a_paused_film_asks_for_no_more_frames() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    assert!(!stage.draw(SIZE).again);
    stage.view.set_playing(true);
    assert!(stage.draw(SIZE).again);
    stage.view.set_playing(false);
    assert!(!stage.draw(SIZE).again);
}

#[test]
fn a_busy_picture_is_asked_for_again() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    let canvases = stage.bench.canvases();
    let held = canvases.hold();
    let at = stage.bench.at();
    assert!(stage.view.draw(&mut stage.bench.player, SIZE, at).again);
    drop(held);
}

#[test]
fn a_waiting_readback_is_drawn_once_more() {
    let mut stage = Stage::new();
    stage.view.film((1, 1));
    stage.command(open("hdr10", 0, true));
    assert!(stage.draw(SIZE).again);
    let settled = (0..3).any(|_| {
        poll(&stage.gpu);
        !stage.draw(SIZE).again
    });
    assert!(settled);
}

#[test]
fn forgetting_a_film_shows_none_of_it() {
    let (mut stage, _) = Stage::showing("bitmap", 400);
    assert!(stage.has_subtitles());
    stage.view.set_playing(true);
    stage.view.forget_film();
    assert!(!stage.has_subtitles());
    for size in [SIZE, OTHER_SIZE] {
        let drawn = stage.draw(size);
        assert!(drawn.texture.is_none());
        assert!(!drawn.again);
    }
}

#[test]
fn forgetting_a_film_leaves_the_texture_alone() {
    let (mut stage, texture) = Stage::showing("mp4", 0);
    let last = stage.pixels(&texture);
    stage.view.forget_film();
    assert_eq!(stage.pixels(&texture), last);
    // The next film draws into a texture of its own, which has to be shown anew.
    stage.view.film((1, 1));
    stage.seek(1_000);
    let next = stage.draw(SIZE).texture.unwrap();
    assert_ne!(stage.pixels(&next), last);
    assert_eq!(stage.pixels(&texture), last);
}

#[test]
fn the_shape_of_the_film_is_kept() {
    let mut stage = Stage::new();
    stage.view.ambient = 0.0;
    stage.view.film((4, 1));
    stage.command(open("mp4", 0, true));
    let texture = stage.draw(SIZE).texture.unwrap();
    let pixels = stage.pixels(&texture);
    let row = SIZE.0 as usize * 4;
    let (above, rest) = pixels.split_at(row);
    assert!(is_black(above));
    assert!(!is_black(rest));
}

#[test]
fn a_new_film_tells_the_player_the_size() {
    let canvas = |bench: &mut Bench| {
        bench.settle();
        let picture = bench.player.frame_at(bench.at());
        picture
            .subtitles
            .map(|canvas| (canvas.width(), canvas.height()))
    };
    let (mut stage, _) = Stage::showing("bitmap", 400);
    assert_eq!(canvas(&mut stage.bench), Some(SIZE));
    // A new player takes the place of one that failed.
    stage.bench = player(None);
    stage.show("bitmap", 400);
    assert_eq!(canvas(&mut stage.bench), Some(SIZE));
}

#[test]
fn pictures_and_subtitles_from_upload_buffers_are_drawn() {
    let mut stage = Stage::with(true);
    stage.view.film((1, 1));
    stage.command(open("bitmap", 400, true));
    let texture = stage.draw(SIZE).texture.unwrap();
    assert!(!is_black(&stage.pixels(&texture)));
    stage.draw(SIZE);
    assert!(stage.has_subtitles());
    let with = stage.pixels(&texture);
    stage.command(subtitle(None));
    stage.draw(SIZE);
    assert_ne!(stage.pixels(&texture), with);
}

#[test]
fn a_refused_subtitle_image_takes_the_old_one_off() {
    let mut stage = Stage::new();
    let renderer = stage.view.renderer.as_mut().unwrap();
    let (device, queue) = (&stage.gpu.device, &stage.gpu.queue);
    let pixels = [255; 16];
    let mut image = SubtitleImage {
        pixels: &pixels,
        width: 2,
        height: 2,
        content: Some(koma_render::layout::Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        }),
    };
    assert_eq!(
        give_subtitles(renderer, device, queue, None, Some(&image)),
        Ok(())
    );
    assert!(renderer.has_subtitles());
    image.width = 3;
    let given = give_subtitles(renderer, device, queue, None, Some(&image));
    assert_eq!(given, Err(RenderError::SubtitleImage));
    assert!(!renderer.has_subtitles());
}

#[test]
fn a_film_after_the_end_is_drawn_with_its_subtitles() {
    let (mut stage, _) = Stage::showing("bitmap", 400);
    // As good as a new one: it holds nothing.
    let mut renderer = stage.view.renderer.take().unwrap();
    stage.view.end();
    renderer.forget_film();
    stage.view.set_renderer(renderer);
    stage.view.film((1, 1));
    stage.seek(400);
    stage.draw(SIZE);
    stage.draw(SIZE);
    assert!(stage.has_subtitles());
}

#[test]
fn the_view_makes_a_renderer_when_none_was_given_and_ends_with_it() {
    let mut stage = Stage::new();
    let shared = stage.view.renderer.take().unwrap();
    stage.view.film((1, 1));
    stage.command(open("mp4", 0, true));
    let texture = stage.draw(SIZE).texture.unwrap();
    assert!(!is_black(&stage.pixels(&texture)));
    // Another one is not taken: it would have no picture to draw.
    stage.view.set_renderer(shared);
    let texture = stage.draw(OTHER_SIZE).texture.unwrap();
    assert!(!is_black(&stage.pixels(&texture)));
    stage.view.end();
    assert!(stage.view.renderer.is_none());
    stage.view.end();
    stage.view.set_playing(true);
    let drawn = stage.draw(SIZE);
    assert!(drawn.texture.is_none() && !drawn.again);
}

#[test]
fn a_hardware_picture_goes_through_draw_surface() {
    let mut stage = Stage::new();
    stage.view.film((3, 2));
    stage.command(open("mp4", 0, true));
    stage.draw(SIZE);
    stage.fake_hardware();
    let at = stage.bench.at();
    let drawn = stage.view.draw(&mut stage.bench.player, OTHER_SIZE, at);
    assert!(drawn.texture.is_some());
    assert_eq!(drawn.error, None);
    let call = Call {
        sample_aspect: (3, 2),
        ambient: AMBIENT,
        subtitles: false,
    };
    assert_eq!(calls(), [call]);
    assert_eq!(stage.bench.held(), 1);
    poll(&stage.gpu);
    assert_eq!(stage.bench.held(), 0);
}

#[test]
fn a_refused_surface_gives_the_subtitles_again() {
    let (mut stage, _) = Stage::showing("bitmap", 400);
    stage.fake_hardware();
    REFUSE.set(Some(RenderError::HardwareImport));
    // The player's threads do not run from here on, so that it has nothing new to say about the subtitles.
    let at = stage.bench.at();
    let drawn = stage.view.draw(&mut stage.bench.player, OTHER_SIZE, at);
    assert_eq!(drawn.error, Some(RenderError::HardwareImport));
    assert!(!stage.has_subtitles());
    assert_eq!(stage.bench.held(), 0);
    // Paused, and nothing is new: the failed draw alone asks for this one.
    REFUSE.set(None);
    stage.view.draw(&mut stage.bench.player, OTHER_SIZE, at);
    let subtitles: Vec<bool> = calls().iter().map(|call| call.subtitles).collect();
    assert_eq!(subtitles, [true, true]);
    stage.view.draw(&mut stage.bench.player, OTHER_SIZE, at);
    assert_eq!(calls().len(), 2);
}

#[test]
fn an_error_is_logged_once_for_each_film() {
    let (mut stage, _) = Stage::showing("mp4", 0);
    stage.fake_hardware();
    let error = |stage: &mut Stage, refused| {
        REFUSE.set(refused);
        // Another size each time, so that there is something to draw.
        let size = (OTHER_SIZE.0 + u32::try_from(calls().len()).unwrap(), 90);
        stage.draw(size).error
    };
    let import = Some(RenderError::HardwareImport);
    let plane = Some(RenderError::PlaneMismatch { plane: 0 });
    assert_eq!(error(&mut stage, import), import);
    assert_eq!(error(&mut stage, import), None);
    assert_eq!(error(&mut stage, plane), plane);
    assert_eq!(error(&mut stage, None), None);
    assert_eq!(error(&mut stage, import), None);
    assert_eq!(error(&mut stage, plane), None);
    assert_eq!(calls().len(), 6);

    stage.view.film((1, 1));
    stage.seek(1_000);
    stage.view.draw_gpu = Renderer::draw_gpu;
    assert_eq!(stage.draw(SIZE).error, None);
    stage.fake_hardware();
    assert_eq!(error(&mut stage, import), import);
}

#[test]
fn the_output_carries_what_the_player_saw() {
    let picture = Picture {
        frame: None,
        staged: None,
        fresh: true,
        discontinuity: true,
        elapsed: Duration::from_millis(40),
        busy: false,
        skipped: 0,
        media: None,
        subtitles: None,
        fresh_subtitles: false,
        staged_subtitles: None,
    };
    let output = output(0.3, &picture);
    assert_eq!(output.scaler, Scaler::Bicubic);
    assert_eq!(output.encoding, Encoding::Srgb8);
    assert!((output.ambient - 0.3).abs() < f32::EPSILON);
    assert!(output.dynamic_peak);
    assert_eq!(output.glass, None);
    let timing = FrameTiming {
        new: true,
        discontinuity: true,
        elapsed: Duration::from_millis(40),
    };
    assert_eq!(output.frame, timing);
}
