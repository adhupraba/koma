//! Humble Slint window wiring for `koma-viewer` (ADR-0046).
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use koma_core::{Command, MediaTime, PlayerEvent, Track};
use koma_player::{Player, gpu_frame, source_frame, subtitle_image};
use koma_render::frame::RenderError;
use koma_render::{
    Encoding, FrameTiming, Glass, Output, Renderer, Scaler, TIMESTAMP_COUNT, glass_size,
};
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, GraphicsAPI, Image, LogicalSize, RenderingState, Timer, TimerMode};

use crate::gpu::GpuContext;
use crate::ui::ViewerWindow;
use crate::viewer::{
    Action, GlowLevel, Key, RenderSettings, SubtitleUploads, Viewer, glass_panel_clip, needs_draw,
    tail_percentile, title_suffix, warmup_skip,
};

/// Timestamp pairs written per `--measure` draw: convert, scale, output, ambient sum, glass and subtitles.
const PASS_PAIRS: usize = TIMESTAMP_COUNT as usize / 2;

/// Options for running the viewer window.
pub struct WindowOptions {
    /// Window title (film file name only; never a path).
    pub title: String,
    /// Coded film size `(width, height)` in pixels.
    pub film_size: (u32, u32),
    /// Sample aspect ratio `(num, den)`.
    pub sample_aspect: (u32, u32),
    /// Film duration, when known.
    pub duration: Option<MediaTime>,
    /// Optional measurement duration for Task 15 benchmarks.
    pub measure_secs: Option<u64>,
    /// Initial ambient glow level.
    pub glow: GlowLevel,
    /// Whether the glass test panel is shown at start-up.
    pub glass: bool,
    /// The film's tracks, for the track keys and the window title.
    pub tracks: Vec<Track>,
}

struct TimestampCollector {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    readback: wgpu::Buffer,
    resolve_size: u64,
    period_ms: f64,
}

impl TimestampCollector {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let resolve_size = u64::from(TIMESTAMP_COUNT) * 8;
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("koma-viewer timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: TIMESTAMP_COUNT,
        });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koma-viewer ts resolve"),
            size: resolve_size,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("koma-viewer ts readback"),
            size: resolve_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let period_ms = f64::from(queue.get_timestamp_period()) / 1_000_000.0;
        Some(Self {
            query_set,
            resolve,
            readback,
            resolve_size,
            period_ms,
        })
    }

    fn read_passes(&self, device: &wgpu::Device) -> Option<[f64; PASS_PAIRS]> {
        let slice = self.readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let raw = slice.get_mapped_range().ok()?;
        let s: [u64; TIMESTAMP_COUNT as usize] = std::array::from_fn(|i| {
            let mut bytes = [0_u8; 8];
            bytes.copy_from_slice(&raw[i * 8..i * 8 + 8]);
            u64::from_le_bytes(bytes)
        });
        drop(raw);
        self.readback.unmap();
        // Per-pass tick deltas are well within f64 exact integer range.
        #[allow(clippy::cast_precision_loss)]
        let ms = |a: u64, b: u64| {
            if a == u64::MAX || b == u64::MAX {
                0.0
            } else {
                b.saturating_sub(a) as f64 * self.period_ms
            }
        };
        Some(std::array::from_fn(|i| ms(s[2 * i], s[2 * i + 1])))
    }
}

struct MeasureState {
    started: Instant,
    limit: Duration,
    ui_ms: Vec<f64>,
    /// Those of `ui_ms` in which the subtitles changed.
    ui_change_ms: Vec<f64>,
    uploads: SubtitleUploads,
    convert_ms: Vec<f64>,
    scale_ms: Vec<f64>,
    output_ms: Vec<f64>,
    ambient_sum_ms: Vec<f64>,
    glass_ms: Vec<f64>,
    subtitle_ms: Vec<f64>,
    gpu_sum_ms: Vec<f64>,
    timestamps: Option<TimestampCollector>,
    printed: bool,
}

impl MeasureState {
    fn new(secs: u64, device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            started: Instant::now(),
            limit: Duration::from_secs(secs),
            ui_ms: Vec::new(),
            ui_change_ms: Vec::new(),
            uploads: SubtitleUploads::default(),
            convert_ms: Vec::new(),
            scale_ms: Vec::new(),
            output_ms: Vec::new(),
            ambient_sum_ms: Vec::new(),
            glass_ms: Vec::new(),
            subtitle_ms: Vec::new(),
            gpu_sum_ms: Vec::new(),
            timestamps: TimestampCollector::new(device, queue),
            printed: false,
        }
    }

    fn print_report(&mut self, adapter_label: &str, hw_decode_label: &str) {
        if self.printed {
            return;
        }
        self.printed = true;
        // Drop initial warm-up frames when enough samples exist.
        let ui_skip = warmup_skip(self.ui_ms.len());
        let gpu_skip = warmup_skip(self.convert_ms.len());
        let change_skip = warmup_skip(self.ui_change_ms.len());
        let frames = self.ui_ms.len().saturating_sub(ui_skip);
        tracing::info!(
            adapter = adapter_label,
            hw_decode = hw_decode_label,
            frames,
            ui_p50_ms = tail_percentile(&mut self.ui_ms, ui_skip, 0.50),
            ui_p99_ms = tail_percentile(&mut self.ui_ms, ui_skip, 0.99),
            ui_max_ms = tail_percentile(&mut self.ui_ms, ui_skip, 1.0),
            subtitle_changes = self.ui_change_ms.len(),
            ui_change_p50_ms = tail_percentile(&mut self.ui_change_ms, change_skip, 0.50),
            ui_change_p99_ms = tail_percentile(&mut self.ui_change_ms, change_skip, 0.99),
            ui_change_max_ms = tail_percentile(&mut self.ui_change_ms, change_skip, 1.0),
            subtitles_staged = self.uploads.staged,
            subtitles_direct = self.uploads.direct,
            subtitles_direct_late = self.uploads.late_direct,
            gpu_convert_p50_ms = tail_percentile(&mut self.convert_ms, gpu_skip, 0.50),
            gpu_convert_p99_ms = tail_percentile(&mut self.convert_ms, gpu_skip, 0.99),
            gpu_scale_p50_ms = tail_percentile(&mut self.scale_ms, gpu_skip, 0.50),
            gpu_scale_p99_ms = tail_percentile(&mut self.scale_ms, gpu_skip, 0.99),
            gpu_output_p50_ms = tail_percentile(&mut self.output_ms, gpu_skip, 0.50),
            gpu_output_p99_ms = tail_percentile(&mut self.output_ms, gpu_skip, 0.99),
            gpu_ambient_sum_p50_ms = tail_percentile(&mut self.ambient_sum_ms, gpu_skip, 0.50),
            gpu_ambient_sum_p99_ms = tail_percentile(&mut self.ambient_sum_ms, gpu_skip, 0.99),
            gpu_glass_p50_ms = tail_percentile(&mut self.glass_ms, gpu_skip, 0.50),
            gpu_glass_p99_ms = tail_percentile(&mut self.glass_ms, gpu_skip, 0.99),
            gpu_subtitle_p50_ms = tail_percentile(&mut self.subtitle_ms, gpu_skip, 0.50),
            gpu_subtitle_p99_ms = tail_percentile(&mut self.subtitle_ms, gpu_skip, 0.99),
            gpu_sum_p50_ms = tail_percentile(&mut self.gpu_sum_ms, gpu_skip, 0.50),
            gpu_sum_p99_ms = tail_percentile(&mut self.gpu_sum_ms, gpu_skip, 0.99),
            "viewer measurement summary"
        );
    }
}

#[allow(clippy::struct_excessive_bools)] // independent one-shot flags of the window wiring, not states
struct RenderState {
    renderer: Option<Renderer>,
    video_texture: Option<(wgpu::Texture, (u32, u32))>,
    glass_texture: Option<wgpu::Texture>,
    has_drawn: bool,
    settings_changed: bool,
    /// The renderer is new or has lost the current subtitles, so they are given again.
    lost_subtitles: bool,
    sized_from_monitor: bool,
    measure: Option<MeasureState>,
}

fn map_slint_key(text: &str) -> Key {
    let mut chars = text.chars();
    let Some(ch) = chars.next() else {
        return Key::Other;
    };
    if chars.next().is_some() {
        return Key::Other;
    }
    if ch == ' ' || ch == char::from(slint::platform::Key::Space) {
        Key::Space
    } else if ch == char::from(slint::platform::Key::LeftArrow) {
        Key::Left
    } else if ch == char::from(slint::platform::Key::RightArrow) {
        Key::Right
    } else if ch == char::from(slint::platform::Key::Escape) {
        Key::Escape
    } else if matches!(ch, 'a' | 'A') {
        Key::Ambient
    } else if matches!(ch, 'd' | 'D') {
        Key::DynamicPeak
    } else if matches!(ch, 'g' | 'G') {
        Key::Glass
    } else if matches!(ch, 't' | 'T') {
        Key::Audio
    } else if matches!(ch, 'c' | 'C') {
        Key::Subtitles
    } else if ch == '[' {
        Key::DelayDown
    } else if ch == ']' {
        Key::DelayUp
    } else if matches!(ch, 's' | 'S') {
        Key::SubtitleSize
    } else if matches!(ch, 'y' | 'Y') {
        Key::SubtitleColour
    } else if matches!(ch, 'b' | 'B') {
        Key::SubtitleBackground
    } else {
        Key::Other
    }
}

/// Sets the window title from the film's name, the render settings and the chosen tracks.
fn update_title(window: &ViewerWindow, viewer: &Viewer, base_title: &str) {
    let suffix = title_suffix(viewer.render_settings());
    let audio = viewer.audio_title();
    let subtitles = viewer.subtitle_title();
    window.set_window_title(format!("{base_title}{suffix}{audio}{subtitles}").into());
}

fn dispatch_actions(
    actions: &[Action],
    player: &RefCell<Option<Player>>,
    window: &ViewerWindow,
    render_state: &RefCell<RenderState>,
    viewer: &RefCell<Viewer>,
    base_title: &str,
) {
    for action in actions {
        match action {
            Action::Send(cmd) => {
                if let Some(p) = player.borrow().as_ref() {
                    p.command(cmd.clone());
                }
            }
            Action::Redraw => {
                render_state.borrow_mut().settings_changed = true;
                let settings = viewer.borrow().render_settings();
                update_title(window, &viewer.borrow(), base_title);
                window.set_glass_visible(settings.glass);
                window.window().request_redraw();
            }
            Action::Close => {
                let _ = window.hide();
                let _ = slint::quit_event_loop();
            }
        }
    }
}

fn create_video_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("koma-viewer video texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn create_glass_texture(device: &wgpu::Device, size: (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("koma-viewer glass texture"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

/// Creates the picture texture and its quarter-size glass texture together so they share one lifecycle.
fn create_view_textures(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::Texture) {
    (
        create_video_texture(device, width, height),
        create_glass_texture(device, glass_size((width, height))),
    )
}

fn build_output(
    settings: RenderSettings,
    glass: Option<&wgpu::Texture>,
    scale_factor: f32,
    frame: FrameTiming,
) -> Output<'_> {
    Output {
        ambient: settings.ambient,
        glass: glass
            .zip(settings.glass_sigma_px(scale_factor))
            .map(|(target, sigma_px)| Glass { target, sigma_px }),
        dynamic_peak: settings.dynamic_peak,
        frame,
        ..Output::new(Scaler::Bicubic, Encoding::Srgb8)
    }
}

fn log_render_error(viewer: &mut Viewer, error: RenderError) {
    if viewer.should_log_error(error) {
        tracing::warn!(%error, "frame render error");
    }
}

/// Runs the Slint viewer window until the user closes it (or `--measure` expires).
///
/// # Errors
/// Fails when Slint cannot initialise its winit + Skia/wgpu backend or create the window.
#[allow(clippy::too_many_lines)] // humble UI wiring function (excluded from coverage per ADR-0046)
pub fn run(
    gpu: GpuContext,
    player: Player,
    events: Receiver<PlayerEvent>,
    options: WindowOptions,
) -> Result<()> {
    let adapter_label = gpu.adapter_label;
    let hw_decode_label = gpu.hw_decode_label;
    let teardown_device = gpu.device;
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("skia-wgpu".into())
        .require_wgpu_30(gpu.config)
        .select()
        .map_err(|err| anyhow::anyhow!("select Slint winit/skia-wgpu backend: {err}"))?;

    let window = ViewerWindow::new().context("create ViewerWindow")?;
    let base_title = Rc::new(options.title);

    let mut initial_viewer = Viewer::with_startup(options.glow, options.glass);
    initial_viewer.set_duration(options.duration);
    initial_viewer.set_tracks(&options.tracks);
    update_title(&window, &initial_viewer, &base_title);
    let viewer = Rc::new(RefCell::new(initial_viewer));
    let player = Rc::new(RefCell::new(Some(player)));
    let render_state = Rc::new(RefCell::new(RenderState {
        renderer: None,
        video_texture: None,
        glass_texture: None,
        has_drawn: false,
        settings_changed: false,
        lost_subtitles: false,
        sized_from_monitor: false,
        measure: None,
    }));

    // Initial pre-show logical size; refined from the real monitor once winit creates the window.
    let (init_w, init_h) =
        Viewer::first_size(options.film_size, options.sample_aspect, (1920, 1080));
    #[allow(clippy::cast_precision_loss)] // logical window dimensions fit exactly in f32
    window
        .window()
        .set_size(LogicalSize::new(init_w as f32, init_h as f32));

    {
        let viewer = Rc::clone(&viewer);
        let player = Rc::clone(&player);
        let render_state = Rc::clone(&render_state);
        let base_title = Rc::clone(&base_title);
        let weak = window.as_weak();
        window.on_key_down(move |text, repeat| {
            let actions = viewer.borrow_mut().key_down(map_slint_key(&text), repeat);
            if let Some(win) = weak.upgrade() {
                dispatch_actions(
                    &actions,
                    &player,
                    &win,
                    &render_state,
                    &viewer,
                    base_title.as_str(),
                );
            }
        });
    }
    {
        let viewer = Rc::clone(&viewer);
        let player = Rc::clone(&player);
        let render_state = Rc::clone(&render_state);
        let base_title = Rc::clone(&base_title);
        let weak = window.as_weak();
        window.on_key_up(move |text| {
            let actions = viewer.borrow_mut().key_up(map_slint_key(&text));
            if let Some(win) = weak.upgrade() {
                dispatch_actions(
                    &actions,
                    &player,
                    &win,
                    &render_state,
                    &viewer,
                    base_title.as_str(),
                );
            }
        });
    }
    {
        let player = Rc::clone(&player);
        window.window().on_close_requested(move || {
            if let Some(p) = player.borrow().as_ref() {
                p.command(Command::Stop);
            }
            let _ = slint::quit_event_loop();
            slint::CloseRequestResponse::HideWindow
        });
    }

    // Drain player events on the UI thread at ~120 Hz so state/picture notifications trigger redraws.
    let event_timer = Timer::default();
    {
        let viewer = Rc::clone(&viewer);
        let player = Rc::clone(&player);
        let render_cb = Rc::clone(&render_state);
        let adapter_for_timer = adapter_label.clone();
        let base_title = Rc::clone(&base_title);
        let weak = window.as_weak();
        event_timer.start(TimerMode::Repeated, Duration::from_millis(8), move || {
            let mut need_redraw = false;
            let mut ended = false;
            let mut retitle = false;
            while let Ok(event) = events.try_recv() {
                if let PlayerEvent::State(koma_core::PlayerState::Error(err)) = event {
                    tracing::error!(%err, "playback error");
                }
                if matches!(event, PlayerEvent::State(koma_core::PlayerState::Ended)) {
                    ended = true;
                }
                if matches!(
                    event,
                    PlayerEvent::Picture | PlayerEvent::State(_) | PlayerEvent::Subtitles
                ) {
                    need_redraw = true;
                }
                if matches!(
                    event,
                    PlayerEvent::Tracks { .. } | PlayerEvent::TrackFailed { .. }
                ) {
                    retitle = true;
                }
                viewer.borrow_mut().on_event(&event);
            }
            // `on_event` asks for no action, so the title is refreshed here.
            if retitle && let Some(win) = weak.upgrade() {
                update_title(&win, &viewer.borrow(), &base_title);
            }
            let stop_now = if let Some(m) = render_cb.borrow_mut().measure.as_mut()
                && (ended || m.started.elapsed() >= m.limit)
            {
                m.print_report(&adapter_for_timer, hw_decode_label);
                true
            } else {
                false
            };
            if stop_now {
                if let Some(p) = player.borrow().as_ref() {
                    p.command(Command::Stop);
                }
                if let Some(win) = weak.upgrade() {
                    let _ = win.hide();
                }
                let _ = slint::quit_event_loop();
                return;
            }
            if need_redraw && let Some(win) = weak.upgrade() {
                win.window().request_redraw();
            }
        });
    }

    let film_size = options.film_size;
    let sample_aspect = options.sample_aspect;
    let measure_secs = options.measure_secs;
    let adapter_for_cb = adapter_label.clone();
    let weak = window.as_weak();
    let viewer_cb = Rc::clone(&viewer);
    let player_cb = Rc::clone(&player);
    let render_cb = Rc::clone(&render_state);

    window
        .window()
        .set_rendering_notifier(move |state, graphics_api| {
            let (Some(win), GraphicsAPI::WGPU30 { device, queue, .. }) =
                (weak.upgrade(), graphics_api)
            else {
                return;
            };
            match state {
                RenderingState::RenderingSetup => {
                    let mut rs = render_cb.borrow_mut();
                    if !rs.sized_from_monitor {
                        rs.sized_from_monitor = true;
                        if let Some(work_area) = win
                            .window()
                            .with_winit_window(|w: &winit::window::Window| {
                                w.current_monitor()
                                    .or_else(|| w.primary_monitor())
                                    .map(|m| {
                                        let s = m.size().to_logical::<u32>(m.scale_factor());
                                        (s.width, s.height)
                                    })
                            })
                            .flatten()
                        {
                            let (w, h) = Viewer::first_size(film_size, sample_aspect, work_area);
                            #[allow(clippy::cast_precision_loss)] // logical dimensions fit in f32
                            win.window().set_size(LogicalSize::new(w as f32, h as f32));
                        }
                    }
                    rs.renderer = Some(Renderer::new(device));
                    rs.lost_subtitles = true;
                    if let Some(secs) = measure_secs {
                        rs.measure = Some(MeasureState::new(secs, device, queue));
                    }
                    let phys = win.window().size();
                    if phys.width > 0 && phys.height > 0 {
                        if let Some(p) = player_cb.borrow().as_ref() {
                            p.set_subtitle_output((phys.width, phys.height));
                        }
                        let (tex, glass_tex) =
                            create_view_textures(device, phys.width, phys.height);
                        let settings = viewer_cb.borrow().render_settings();
                        let mut encoder = device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                        if let Some(renderer) = rs.renderer.as_mut() {
                            let output = build_output(
                                settings,
                                Some(&glass_tex),
                                win.window().scale_factor(),
                                FrameTiming::REPEAT,
                            );
                            let _ = renderer.draw(device, &mut encoder, &tex, output);
                        }
                        queue.submit([encoder.finish()]);
                        if let Ok(img) = Image::try_from(tex.clone()) {
                            win.set_video_image(img);
                        }
                        if let Ok(img) = Image::try_from(glass_tex.clone()) {
                            win.set_glass_image(img);
                        }
                        let (clip_x, clip_width) = glass_panel_clip(glass_tex.width());
                        win.set_glass_clip_x(clip_x);
                        win.set_glass_clip_width(clip_width);
                        win.set_glass_visible(settings.glass);
                        rs.video_texture = Some((tex, (phys.width, phys.height)));
                        rs.glass_texture = Some(glass_tex);
                        rs.has_drawn = true;
                    }
                }
                RenderingState::BeforeRendering => {
                    let t0 = Instant::now();
                    let phys = win.window().size();
                    if phys.width == 0 || phys.height == 0 {
                        return;
                    }
                    let scale_factor = win.window().scale_factor();
                    let refresh_mhz = win
                        .window()
                        .with_winit_window(|w: &winit::window::Window| {
                            w.current_monitor()
                                .and_then(|m| m.refresh_rate_millihertz())
                        })
                        .flatten();
                    let target_time = Viewer::display_time(t0, refresh_mhz);

                    let mut rs = render_cb.borrow_mut();
                    let RenderState {
                        renderer,
                        video_texture,
                        glass_texture,
                        has_drawn,
                        settings_changed,
                        lost_subtitles,
                        measure,
                        ..
                    } = &mut *rs;
                    let Some(renderer) = renderer.as_mut() else {
                        return;
                    };

                    let need_new_textures = video_texture
                        .as_ref()
                        .is_none_or(|(_, size)| *size != (phys.width, phys.height));
                    if need_new_textures {
                        if let Some(p) = player_cb.borrow().as_ref() {
                            p.set_subtitle_output((phys.width, phys.height));
                        }
                        let (tex, glass_tex) =
                            create_view_textures(device, phys.width, phys.height);
                        if let Ok(img) = Image::try_from(tex.clone()) {
                            win.set_video_image(img);
                        }
                        if let Ok(img) = Image::try_from(glass_tex.clone()) {
                            win.set_glass_image(img);
                        }
                        let (clip_x, clip_width) = glass_panel_clip(glass_tex.width());
                        win.set_glass_clip_x(clip_x);
                        win.set_glass_clip_width(clip_width);
                        *video_texture = Some((tex, (phys.width, phys.height)));
                        *glass_texture = Some(glass_tex);
                    }

                    let mut player_guard = player_cb.borrow_mut();
                    let Some(player_ref) = player_guard.as_mut() else {
                        return;
                    };
                    let mut picture = player_ref.frame_at(target_time);
                    let busy = picture.busy;
                    let fresh = picture.fresh;
                    let frame_timing = FrameTiming {
                        new: fresh,
                        discontinuity: picture.discontinuity,
                        elapsed: picture.elapsed,
                    };
                    let mut viewer_ref = viewer_cb.borrow_mut();
                    let settings = viewer_ref.render_settings();
                    // The renderer keeps the subtitles, so they are given only when they change.
                    let fresh_subtitles = std::mem::take(lost_subtitles) || picture.fresh_subtitles;
                    if fresh_subtitles {
                        let staged = picture.staged_subtitles.take();
                        let image = picture.subtitles.map(subtitle_image);
                        if let Some(m) = measure.as_mut()
                            && image.is_some_and(|image| image.content.is_some())
                        {
                            m.uploads.count(staged.is_some(), m.started.elapsed());
                        }
                        if let Some(slot) = staged {
                            renderer.set_subtitles_staged(device, slot);
                        } else if let Err(err) =
                            renderer.set_subtitles(device, queue, image.as_ref())
                        {
                            log_render_error(&mut viewer_ref, err);
                            // A refused image leaves the old text; take it off. `None` cannot fail.
                            let _ = renderer.set_subtitles(device, queue, None);
                        }
                    }
                    let needs = needs_draw(
                        fresh,
                        fresh_subtitles,
                        need_new_textures,
                        *has_drawn,
                        *settings_changed,
                        renderer.wants_redraw(),
                    );

                    let mut timed = false;
                    let is_gpu_frame = picture
                        .frame
                        .and_then(|f| gpu_frame(f, sample_aspect))
                        .is_some();

                    if is_gpu_frame {
                        let mut submitted_gpu = false;
                        if needs
                            && let Some((tex, _)) = video_texture.as_ref()
                            && let Some(gpu_pic) =
                                picture.frame.and_then(|f| gpu_frame(f, sample_aspect))
                        {
                            let output = build_output(
                                settings,
                                glass_texture.as_ref(),
                                scale_factor,
                                frame_timing,
                            );
                            let draw_res = if let Some(m) = measure.as_ref()
                                && let Some(ts) = m.timestamps.as_ref()
                            {
                                renderer
                                    .draw_gpu_timed(
                                        device,
                                        queue,
                                        &gpu_pic,
                                        tex,
                                        output,
                                        &ts.query_set,
                                    )
                                    .inspect(|_| {
                                        timed = true;
                                    })
                            } else {
                                renderer.draw_gpu(device, queue, &gpu_pic, tex, output)
                            };
                            match draw_res {
                                Ok(_sub) => {
                                    viewer_ref.clear_render_error();
                                    if timed
                                        && let Some(m) = measure.as_ref()
                                        && let Some(ts) = m.timestamps.as_ref()
                                    {
                                        let mut resolve_enc = device.create_command_encoder(
                                            &wgpu::CommandEncoderDescriptor::default(),
                                        );
                                        resolve_enc.resolve_query_set(
                                            &ts.query_set,
                                            0..TIMESTAMP_COUNT,
                                            &ts.resolve,
                                            0,
                                        );
                                        resolve_enc.copy_buffer_to_buffer(
                                            &ts.resolve,
                                            0,
                                            &ts.readback,
                                            0,
                                            ts.resolve_size,
                                        );
                                        queue.submit([resolve_enc.finish()]);
                                    }
                                    *has_drawn = true;
                                    submitted_gpu = true;
                                }
                                Err(err) => {
                                    log_render_error(&mut viewer_ref, err);
                                    *has_drawn = false;
                                    // Staged subtitles that still wait for a draw are not lost.
                                    *lost_subtitles = !renderer.has_subtitles();
                                }
                            }
                        }
                        drop(picture);
                        if submitted_gpu && let Some(ticket) = player_ref.defer_release() {
                            queue.on_submitted_work_done(move || ticket.complete());
                        }
                        drop(player_guard);
                    } else {
                        let will_draw = needs;
                        let mut encoder = will_draw.then(|| {
                            device
                                .create_command_encoder(&wgpu::CommandEncoderDescriptor::default())
                        });
                        if fresh {
                            if let Some(slot) = picture.staged.take() {
                                if let Some(enc) = encoder.as_mut() {
                                    renderer.upload_staged(device, queue, enc, slot);
                                    viewer_ref.clear_render_error();
                                }
                            } else if let Some(frame) = picture.frame {
                                let src = source_frame(frame, sample_aspect);
                                match renderer.upload(device, queue, &src) {
                                    Ok(()) => viewer_ref.clear_render_error(),
                                    Err(err) => log_render_error(&mut viewer_ref, err),
                                }
                            }
                        }
                        drop(picture);
                        drop(player_guard);

                        if let Some(mut encoder) = encoder
                            && let Some((tex, _)) = video_texture.as_ref()
                        {
                            let output = build_output(
                                settings,
                                glass_texture.as_ref(),
                                scale_factor,
                                frame_timing,
                            );
                            timed = if let Some(m) = measure.as_ref()
                                && let Some(ts) = m.timestamps.as_ref()
                            {
                                match renderer.draw_timed(
                                    device,
                                    &mut encoder,
                                    tex,
                                    output,
                                    &ts.query_set,
                                ) {
                                    Ok(true) => {
                                        encoder.resolve_query_set(
                                            &ts.query_set,
                                            0..TIMESTAMP_COUNT,
                                            &ts.resolve,
                                            0,
                                        );
                                        encoder.copy_buffer_to_buffer(
                                            &ts.resolve,
                                            0,
                                            &ts.readback,
                                            0,
                                            ts.resolve_size,
                                        );
                                        true
                                    }
                                    Ok(false) => false,
                                    Err(err) => {
                                        log_render_error(&mut viewer_ref, err);
                                        false
                                    }
                                }
                            } else {
                                if let Err(err) = renderer.draw(device, &mut encoder, tex, output) {
                                    log_render_error(&mut viewer_ref, err);
                                }
                                false
                            };
                            queue.submit([encoder.finish()]);
                            *has_drawn = true;
                        }
                    }
                    *settings_changed = false;
                    let ui_ms = t0.elapsed().as_secs_f64() * 1000.0;

                    if let Some(m) = measure.as_mut() {
                        m.ui_ms.push(ui_ms);
                        if fresh_subtitles {
                            m.ui_change_ms.push(ui_ms);
                        }
                        if timed
                            && let Some(ts) = m.timestamps.as_ref()
                            && let Some([c, sc, o, a, g, s]) = ts.read_passes(device)
                        {
                            m.convert_ms.push(c);
                            m.scale_ms.push(sc);
                            m.output_ms.push(o);
                            m.ambient_sum_ms.push(a);
                            m.glass_ms.push(g);
                            m.subtitle_ms.push(s);
                            m.gpu_sum_ms.push(c + sc + o + a + g + s);
                        }
                    }

                    let request_next = viewer_ref.should_redraw(busy) || renderer.wants_redraw();
                    drop(viewer_ref);
                    drop(rs);
                    if request_next {
                        win.window().request_redraw();
                    }
                }
                RenderingState::RenderingTeardown => {
                    let mut rs = render_cb.borrow_mut();
                    if let Some(m) = rs.measure.as_mut() {
                        m.print_report(&adapter_for_cb, hw_decode_label);
                    }
                    win.set_video_image(Image::default());
                    win.set_glass_image(Image::default());
                    win.set_glass_visible(false);
                    rs.video_texture = None;
                    rs.glass_texture = None;
                    rs.settings_changed = false;
                    rs.renderer = None;
                    let _ = device.poll(wgpu::PollType::wait_indefinitely());
                }
                _ => {}
            }
        })
        .map_err(|err| anyhow::anyhow!("install rendering notifier: {err}"))?;

    let run_result = window.run().context("run ViewerWindow");
    drop(event_timer);
    // Stop and drop `Player` (joining its worker threads and freeing FFmpeg HW frames and staging
    // buffers) before dropping `window` or the caller's `wgpu::Device`.
    if let Some(p) = player.borrow_mut().take() {
        p.command(Command::Stop);
        drop(p);
    }
    let _ = teardown_device.poll(wgpu::PollType::wait_indefinitely());
    drop(window);
    run_result
}
