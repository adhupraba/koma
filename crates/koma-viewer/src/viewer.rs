//! Pure viewer view-model: key handling, player event tracking, initial window sizing, and display timing.
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::fmt::Write as _;
use std::mem::{Discriminant, discriminant};
use std::time::{Duration, Instant};

use koma_core::{
    Command, MediaTime, PlayerEvent, PlayerState, SubtitleBackground, SubtitleColour, SubtitleSize,
    TextStyle, Track, TrackId, TrackKind, TrackSource,
};
use koma_render::frame::RenderError;
use koma_render::layout::{Rect, letterbox};

/// Ambient glow level chosen at start-up with `--glow`, in [`AMBIENT_LEVELS`] order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlowLevel {
    /// Ambient glow off.
    Off,
    /// Subtle ambient glow.
    Subtle,
    /// Balanced ambient glow.
    Balanced,
    /// Vivid ambient glow.
    Vivid,
    /// Maximum ambient glow.
    Max,
}

impl GlowLevel {
    /// Returns this level's index in [`AMBIENT_LEVELS`].
    fn index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Subtle => 1,
            Self::Balanced => 2,
            Self::Vivid => 3,
            Self::Max => 4,
        }
    }
}

fn parse_glow(name: &str) -> Option<GlowLevel> {
    match name {
        "off" => Some(GlowLevel::Off),
        "subtle" => Some(GlowLevel::Subtle),
        "balanced" => Some(GlowLevel::Balanced),
        "vivid" => Some(GlowLevel::Vivid),
        "max" => Some(GlowLevel::Max),
        _ => None,
    }
}

/// Parsed command-line options for `koma-viewer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliArgs {
    /// Path to the media file to play.
    pub file: OsString,
    /// Optional measurement duration in seconds (`--measure <seconds>`).
    pub measure_secs: Option<u64>,
    /// Whether hardware decoding is disabled via `--no-hw`.
    pub no_hw: bool,
    /// Initial ambient glow level (`--glow <level>`), off by default.
    pub glow: GlowLevel,
    /// Whether the glass test panel is shown at start-up (`--glass`).
    pub glass: bool,
}

/// Errors from parsing `koma-viewer` command-line arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliError {
    /// No file path was given.
    MissingFile,
    /// `--measure` lacked a valid unsigned integer argument.
    InvalidMeasure,
    /// `--glow` lacked one of the ambient level names.
    InvalidGlow,
    /// An unrecognised flag was passed.
    UnknownOption,
}

/// Parses `koma-viewer` CLI arguments (excluding argv\[0\]).
///
/// # Errors
/// Returns [`CliError::MissingFile`] when no file argument is present, [`CliError::InvalidMeasure`]
/// when `--measure` lacks a valid `u64`, [`CliError::InvalidGlow`] when `--glow` lacks one of the
/// ambient level names, or [`CliError::UnknownOption`] on unrecognised flags.
pub fn parse_args(mut args: impl Iterator<Item = OsString>) -> Result<CliArgs, CliError> {
    let file = args.next().ok_or(CliError::MissingFile)?;
    let mut measure_secs = None;
    let mut no_hw = false;
    let mut glow = GlowLevel::Off;
    let mut glass = false;
    while let Some(arg) = args.next() {
        if arg == "--measure" {
            let secs = args
                .next()
                .and_then(|v| v.to_str().and_then(|s| s.parse::<u64>().ok()))
                .ok_or(CliError::InvalidMeasure)?;
            measure_secs = Some(secs);
        } else if arg == "--no-hw" {
            no_hw = true;
        } else if arg == "--glow" {
            glow = args
                .next()
                .and_then(|v| v.to_str().and_then(parse_glow))
                .ok_or(CliError::InvalidGlow)?;
        } else if arg == "--glass" {
            glass = true;
        } else {
            return Err(CliError::UnknownOption);
        }
    }
    Ok(CliArgs {
        file,
        measure_secs,
        no_hw,
        glow,
        glass,
    })
}

/// Seek step per Left/Right press or repeat (10 seconds).
const SEEK_STEP_NANOS: i64 = 10_000_000_000;

const NANOS_PER_MILLI: i64 = 1_000_000;

/// Subtitle delay step per `[`/`]` press or repeat (100 ms).
const DELAY_STEP_NANOS: i64 = 100 * NANOS_PER_MILLI;

/// Fallback monitor refresh rate in millihertz (60 Hz) when winit reports none.
const DEFAULT_REFRESH_MHZ: u32 = 60_000;

/// Fallback initial window dimensions when both film size and monitor work area are unknown.
const FALLBACK_WINDOW_SIZE: (u32, u32) = (1280, 720);

/// Ambient glow levels cycled by the `A` key: Off, Subtle, Balanced, Vivid and Max.
///
/// Theme token copies, kept here until `koma-ui` provides the tokens under the owner's exception approved on
/// 2026-12-19 (ADR-0046).
const AMBIENT_LEVELS: [f32; 5] = [
    0.0,  // Off (no glow)
    0.3,  // `ambient-subtle`
    0.5,  // `ambient-balanced`
    0.75, // `ambient-vivid`
    1.0,  // `ambient-max`
];

/// Glass blur standard deviation in logical pixels before the window scale factor.
///
/// Theme token copy of the `glass` backdrop blur (24 px), kept here until `koma-ui` provides the tokens under the
/// owner's exception approved on 2026-12-19 (ADR-0046).
const GLASS_BLUR_LOGICAL_PX: f32 = 24.0;

/// Keyboard input recognised by the development viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Space bar: toggle play/pause.
    Space,
    /// Left arrow: seek backward by 10 s.
    Left,
    /// Right arrow: seek forward by 10 s.
    Right,
    /// Escape: stop playback and close the window.
    Escape,
    /// `A`: cycle the ambient glow level.
    Ambient,
    /// `D`: toggle dynamic peak tone mapping.
    DynamicPeak,
    /// `G`: show or hide the glass test panel.
    Glass,
    /// `T`: cycle the audio track.
    Audio,
    /// `C`: cycle the subtitle track, including none.
    Subtitles,
    /// `[`: show the subtitles 100 ms earlier.
    DelayDown,
    /// `]`: show the subtitles 100 ms later.
    DelayUp,
    /// `S`: cycle the plain-text subtitle size.
    SubtitleSize,
    /// `Y`: switch the plain-text subtitle colour.
    SubtitleColour,
    /// `B`: switch the plain-text subtitle background.
    SubtitleBackground,
    /// Any other key (ignored).
    Other,
}

/// Side effect requested by [`Viewer`] for the window host to carry out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Forward a command to [`koma_player::Player`].
    Send(Command),
    /// Redraw the current picture with the updated render settings.
    Redraw,
    /// Close the viewer window.
    Close,
}

/// Renderer settings toggled by the viewer's keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    /// Ambient glow level, from 0 (off) to 1.
    pub ambient: f32,
    /// Whether PQ frames follow the dynamic scene peak instead of the static peak.
    pub dynamic_peak: bool,
    /// Whether the glass test panel is drawn and shown.
    pub glass: bool,
}

impl RenderSettings {
    /// Returns the physical-pixel glass blur sigma when glass is shown, or `None` when it is hidden.
    #[must_use]
    pub fn glass_sigma_px(self, scale_factor: f32) -> Option<f32> {
        if self.glass {
            Some(glass_sigma_px(scale_factor))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScrubState {
    None,
    Holding(MediaTime),
    AwaitingPicture {
        target: MediaTime,
        saw_seeking: bool,
    },
}

/// The film's tracks of one kind, and which of them plays.
#[derive(Default)]
struct Choice {
    tracks: Vec<Track>,
    /// The player's last answer, or the choice not yet answered.
    chosen: Option<TrackId>,
    failed: Option<TrackId>,
}

impl Choice {
    /// The position of the chosen track, or `None` when none of these plays.
    fn index(&self) -> Option<usize> {
        self.tracks
            .iter()
            .position(|track| Some(track.id) == self.chosen)
    }

    /// Chooses a track before the player answers, so that a second press moves on.
    fn choose(&mut self, kind: TrackKind, id: Option<TrackId>) -> Vec<Action> {
        self.chosen = id;
        // The player tries a failed track again when it is chosen again.
        self.failed = None;
        vec![
            Action::Send(Command::SelectTrack { kind, id }),
            Action::Redraw,
        ]
    }

    /// Takes in the player's answer.
    fn answer(&mut self, id: Option<TrackId>) {
        // A failure belongs to one choice; choosing the track again retries it.
        if self.chosen != id {
            self.failed = None;
        }
        self.chosen = id;
    }

    /// Takes in a failure. Only the chosen track counts.
    fn fail(&mut self, id: TrackId) {
        if self.chosen == Some(id) {
            self.failed = Some(id);
        }
    }

    /// The chosen track's position, language and flags for the window title.
    fn name(&self) -> Option<String> {
        let index = self.index()?;
        let track = &self.tracks[index];
        let count = self.tracks.len();
        let language = track.language.as_deref().unwrap_or("und");
        let mut name = format!("{}/{count} {language}", index + 1);
        if track.forced {
            name += " forced";
        }
        if track.hearing_impaired {
            name += " SDH";
        }
        if matches!(track.source, TrackSource::Sidecar(_)) {
            name += " sidecar";
        }
        Some(name)
    }
}

/// Pure decision state for the development viewer window.
pub struct Viewer {
    state: PlayerState,
    position: MediaTime,
    duration: Option<MediaTime>,
    scrub: ScrubState,
    last_error: Option<Discriminant<RenderError>>,
    ambient_level: usize,
    dynamic_peak: bool,
    glass: bool,
    audio: Choice,
    subtitles: Choice,
    delay_nanos: i64,
    style: TextStyle,
}

impl Default for Viewer {
    fn default() -> Self {
        Self::new()
    }
}

impl Viewer {
    /// Creates a new idle viewer state with the default render settings.
    #[must_use]
    pub fn new() -> Self {
        Self::with_startup(GlowLevel::Off, false)
    }

    /// Creates a new idle viewer state with the given ambient glow level and glass panel state.
    #[must_use]
    pub fn with_startup(glow: GlowLevel, glass: bool) -> Self {
        Self {
            state: PlayerState::Idle,
            position: MediaTime::ZERO,
            duration: None,
            scrub: ScrubState::None,
            last_error: None,
            ambient_level: glow.index(),
            dynamic_peak: true,
            glass,
            audio: Choice::default(),
            subtitles: Choice::default(),
            delay_nanos: 0,
            style: TextStyle::default(),
        }
    }

    /// Returns the current render settings selected by the viewer's keys.
    #[must_use]
    pub fn render_settings(&self) -> RenderSettings {
        RenderSettings {
            ambient: AMBIENT_LEVELS[self.ambient_level],
            dynamic_peak: self.dynamic_peak,
            glass: self.glass,
        }
    }

    /// Records the open film's duration for clamping seek targets.
    pub fn set_duration(&mut self, duration: Option<MediaTime>) {
        self.duration = duration;
    }

    /// Records the open film's audio and subtitle tracks, in Playable order.
    pub fn set_tracks(&mut self, tracks: &[Track]) {
        let of = |kind| {
            let tracks = tracks.iter().filter(|track| track.kind == kind);
            tracks.cloned().collect()
        };
        self.audio.tracks = of(TrackKind::Audio);
        self.subtitles.tracks = of(TrackKind::Subtitle);
    }

    /// The window-title part that names the audio track, empty unless there are several and one plays.
    pub fn audio_title(&self) -> String {
        match self.audio.name() {
            Some(name) if self.audio.tracks.len() > 1 => {
                let failed = if self.audio.failed.is_some() {
                    ", failed"
                } else {
                    ""
                };
                format!(" (audio {name}{failed})")
            }
            _ => String::new(),
        }
    }

    /// The window-title part that names the subtitles, empty for a film without any.
    pub fn subtitle_title(&self) -> String {
        if self.subtitles.tracks.is_empty() {
            return String::new();
        }
        let name = self.subtitles.name();
        let failed = name.is_some() && self.subtitles.failed.is_some();
        let mut title = format!(" (subtitles {}", name.as_deref().unwrap_or("off"));
        if self.delay_nanos != 0 {
            let millis = self.delay_nanos / NANOS_PER_MILLI;
            // Writing to a `String` cannot fail.
            let _ = write!(title, ", delay {millis} ms");
        }
        if failed {
            title += ", failed";
        }
        title.push(')');
        title
    }

    /// Chooses the audio track after the current one, and after the last the first. Off is not part of the cycle:
    /// silence is a matter of the volume, and with two tracks one press must lead to the other.
    fn next_audio_track(&mut self) -> Vec<Action> {
        let count = self.audio.tracks.len();
        if count < 2 {
            return Vec::new();
        }
        let next = self.audio.index().map_or(0, |index| (index + 1) % count);
        let id = self.audio.tracks[next].id;
        self.audio.choose(TrackKind::Audio, Some(id))
    }

    /// Chooses the track after the current one: off, then each subtitle track, then off again.
    fn next_subtitle_track(&mut self) -> Vec<Action> {
        if self.subtitles.tracks.is_empty() {
            return Vec::new();
        }
        let next = self.subtitles.index().map_or(0, |index| index + 1);
        let id = self.subtitles.tracks.get(next).map(|track| track.id);
        self.subtitles.choose(TrackKind::Subtitle, id)
    }

    fn shift_subtitles(&mut self, step_nanos: i64) -> Vec<Action> {
        self.delay_nanos = self.delay_nanos.saturating_add(step_nanos);
        let delay = MediaTime::from_nanos(self.delay_nanos);
        vec![
            Action::Send(Command::SetSubtitleDelay(delay)),
            Action::Redraw,
        ]
    }

    fn send_style(&self) -> Vec<Action> {
        vec![Action::Send(Command::SetSubtitleStyle(self.style))]
    }

    /// Handles a key press (or auto-repeat) and returns up to two actions.
    pub fn key_down(&mut self, key: Key, repeat: bool) -> Vec<Action> {
        match key {
            Key::Space if !repeat => {
                let command = if is_active_state(self.state) {
                    Command::Pause
                } else {
                    Command::Play
                };
                vec![Action::Send(command)]
            }
            Key::Left | Key::Right => {
                let base = match self.scrub {
                    ScrubState::Holding(target) | ScrubState::AwaitingPicture { target, .. } => {
                        target
                    }
                    ScrubState::None => self.position,
                };
                let delta = if key == Key::Right {
                    SEEK_STEP_NANOS
                } else {
                    -SEEK_STEP_NANOS
                };
                let target = clamp_target(base.as_nanos().saturating_add(delta), self.duration);
                self.scrub = ScrubState::Holding(target);
                vec![Action::Send(Command::Scrub(target))]
            }
            Key::Escape if !repeat => vec![Action::Send(Command::Stop), Action::Close],
            Key::Ambient if !repeat => {
                self.ambient_level = (self.ambient_level + 1) % AMBIENT_LEVELS.len();
                vec![Action::Redraw]
            }
            Key::DynamicPeak if !repeat => {
                self.dynamic_peak = !self.dynamic_peak;
                vec![Action::Redraw]
            }
            Key::Glass if !repeat => {
                self.glass = !self.glass;
                vec![Action::Redraw]
            }
            Key::Audio if !repeat => self.next_audio_track(),
            Key::Subtitles if !repeat => self.next_subtitle_track(),
            Key::DelayDown => self.shift_subtitles(-DELAY_STEP_NANOS),
            Key::DelayUp => self.shift_subtitles(DELAY_STEP_NANOS),
            Key::SubtitleSize if !repeat => {
                self.style.size = match self.style.size {
                    SubtitleSize::Medium => SubtitleSize::Large,
                    SubtitleSize::Large => SubtitleSize::Small,
                    SubtitleSize::Small => SubtitleSize::Medium,
                };
                self.send_style()
            }
            Key::SubtitleColour if !repeat => {
                self.style.colour = match self.style.colour {
                    SubtitleColour::White => SubtitleColour::Yellow,
                    SubtitleColour::Yellow => SubtitleColour::White,
                };
                self.send_style()
            }
            Key::SubtitleBackground if !repeat => {
                self.style.background = match self.style.background {
                    SubtitleBackground::Outline => SubtitleBackground::Box,
                    SubtitleBackground::Box => SubtitleBackground::Outline,
                };
                self.send_style()
            }
            _ => Vec::new(),
        }
    }

    /// Handles a key release and returns any resulting actions.
    pub fn key_up(&mut self, key: Key) -> Vec<Action> {
        match (key, self.scrub) {
            (Key::Left | Key::Right, ScrubState::Holding(target)) => {
                self.scrub = ScrubState::AwaitingPicture {
                    target,
                    saw_seeking: false,
                };
                vec![Action::Send(Command::Seek(target))]
            }
            _ => Vec::new(),
        }
    }

    /// Updates state from a [`PlayerEvent`].
    pub fn on_event(&mut self, event: &PlayerEvent) {
        match event {
            PlayerEvent::State(state) => {
                self.state = *state;
                match (state, self.scrub) {
                    (
                        PlayerState::Idle
                        | PlayerState::Opening
                        | PlayerState::Ended
                        | PlayerState::Error(_),
                        _,
                    ) => {
                        self.scrub = ScrubState::None;
                    }
                    (PlayerState::Seeking, ScrubState::AwaitingPicture { target, .. }) => {
                        self.scrub = ScrubState::AwaitingPicture {
                            target,
                            saw_seeking: true,
                        };
                    }
                    (
                        PlayerState::Playing | PlayerState::Paused,
                        ScrubState::AwaitingPicture {
                            target,
                            saw_seeking: true,
                        },
                    ) => {
                        self.position = target;
                        self.scrub = ScrubState::None;
                    }
                    _ => {}
                }
            }
            PlayerEvent::Position(pos) => {
                self.position = *pos;
            }
            PlayerEvent::Tracks {
                audio, subtitle, ..
            } => {
                self.audio.answer(*audio);
                self.subtitles.answer(*subtitle);
            }
            PlayerEvent::TrackFailed { id, .. } => {
                self.audio.fail(*id);
                self.subtitles.fail(*id);
            }
            PlayerEvent::Picture => {
                if let ScrubState::AwaitingPicture { target, .. } = self.scrub {
                    self.position = target;
                    self.scrub = ScrubState::None;
                }
            }
            _ => {}
        }
    }

    /// Whether the window should request another redraw after presenting a frame.
    #[must_use]
    pub fn should_redraw(&self, busy: bool) -> bool {
        busy || is_active_state(self.state)
    }

    /// Returns `true` the first time an error of this kind occurs since the last successful frame.
    pub fn should_log_error(&mut self, error: RenderError) -> bool {
        let kind = discriminant(&error);
        if self.last_error == Some(kind) {
            return false;
        }
        self.last_error = Some(kind);
        true
    }

    /// Clears the remembered render error after a frame uploads and draws cleanly.
    pub fn clear_render_error(&mut self) {
        self.last_error = None;
    }

    /// Computes the initial window size: the film's display size, scaled down if needed to fit within 80 % of
    /// `work_area` while keeping the film's display aspect ratio.
    #[must_use]
    pub fn first_size(
        film: (u32, u32),
        sample_aspect: (u32, u32),
        work_area: (u32, u32),
    ) -> (u32, u32) {
        let max_w = four_fifths(work_area.0);
        let max_h = four_fifths(work_area.1);
        if film.0 == 0 || film.1 == 0 {
            return if max_w > 0 && max_h > 0 {
                (max_w, max_h)
            } else {
                FALLBACK_WINDOW_SIZE
            };
        }
        let (sar_n, sar_d) = if sample_aspect.0 == 0 || sample_aspect.1 == 0 {
            (1, 1)
        } else {
            sample_aspect
        };
        let (disp_w, disp_h) = if sar_n >= sar_d {
            (round_mul_div(film.0, sar_n, sar_d), film.1)
        } else {
            (film.0, round_mul_div(film.1, sar_d, sar_n))
        };
        if max_w == 0 || max_h == 0 || (disp_w <= max_w && disp_h <= max_h) {
            return (disp_w, disp_h);
        }
        let rect = letterbox((disp_w, disp_h), (1, 1), (max_w, max_h)).unwrap_or(Rect {
            x: 0,
            y: 0,
            width: max_w,
            height: max_h,
        });
        (rect.width, rect.height)
    }

    /// Estimates the presentation instant of the next frame: `now` plus one monitor refresh period (defaulting to
    /// 60 Hz when `refresh_millihertz` is `None` or zero).
    #[must_use]
    pub fn display_time(now: Instant, refresh_millihertz: Option<u32>) -> Instant {
        let mhz = refresh_millihertz
            .filter(|&rate| rate > 0)
            .unwrap_or(DEFAULT_REFRESH_MHZ);
        now + Duration::from_nanos(1_000_000_000_000_u64 / u64::from(mhz))
    }
}

/// Whether the video texture must be drawn: a new picture, new subtitles, a new texture, no successful draw yet, a
/// render-setting change, or a pending histogram readback (`Renderer::wants_redraw`).
#[must_use]
#[allow(clippy::fn_params_excessive_bools)] // plan-fixed interface: six independent redraw reasons
pub fn needs_draw(
    fresh: bool,
    fresh_subtitles: bool,
    new_texture: bool,
    has_drawn: bool,
    settings_changed: bool,
    wants_redraw: bool,
) -> bool {
    fresh || fresh_subtitles || new_texture || !has_drawn || settings_changed || wants_redraw
}

/// Converts the logical glass blur to the physical-pixel sigma that `koma_render::Glass` takes.
#[must_use]
pub fn glass_sigma_px(scale_factor: f32) -> f32 {
    GLASS_BLUR_LOGICAL_PX * scale_factor
}

/// Computes the glass panel's source clip `(x, width)` in glass texture texels for the right third of
/// `glass_width`: the left edge is rounded to the nearest texel and the clip ends exactly at the right edge.
#[must_use]
pub fn glass_panel_clip(glass_width: u32) -> (i32, i32) {
    let x = (u64::from(glass_width) * 2 + 1) / 3;
    let width = u64::from(glass_width) - x;
    let to_i32 = |value: u64| i32::try_from(value).unwrap_or(i32::MAX);
    (to_i32(x), to_i32(width))
}

/// Window-title suffix shown while dynamic peak is switched off.
#[must_use]
pub fn title_suffix(settings: RenderSettings) -> &'static str {
    if settings.dynamic_peak {
        ""
    } else {
        " (dynamic peak off)"
    }
}

fn is_active_state(state: PlayerState) -> bool {
    matches!(
        state,
        PlayerState::Playing | PlayerState::Opening | PlayerState::Buffering | PlayerState::Seeking
    )
}

fn clamp_target(raw_nanos: i64, duration: Option<MediaTime>) -> MediaTime {
    let non_negative = raw_nanos.max(0);
    let clamped = match duration {
        Some(limit) => non_negative.min(limit.as_nanos().max(0)),
        None => non_negative,
    };
    MediaTime::from_nanos(clamped)
}

fn four_fifths(value: u32) -> u32 {
    // 4/5 of any u32 is strictly less than or equal to u32::MAX.
    #[allow(clippy::cast_possible_truncation)]
    let scaled = ((u64::from(value) * 4) / 5) as u32;
    scaled
}

fn round_mul_div(value: u32, num: u32, den: u32) -> u32 {
    let scaled = (u128::from(value) * u128::from(num) + u128::from(den) / 2) / u128::from(den);
    u32::try_from(scaled).unwrap_or(u32::MAX).max(1)
}

/// Number of initial warm-up samples to discard when summarising `--measure` runs.
#[must_use]
pub fn warmup_skip(sample_count: usize) -> usize {
    if sample_count > 20 { 10 } else { 0 }
}

/// How the subtitles of a `--measure` run reached the renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleUploads {
    /// Copied by the subtitle thread into an upload buffer.
    pub staged: u32,
    /// Copied by the UI thread, for want of an upload buffer.
    pub direct: u32,
    /// Those of `direct` after the first second of the run.
    pub late_direct: u32,
}

impl SubtitleUploads {
    /// Counts one upload, `since` the start of the run.
    pub fn count(&mut self, staged: bool, since: Duration) {
        if staged {
            self.staged += 1;
            return;
        }
        self.direct += 1;
        if since > Duration::from_secs(1) {
            self.late_direct += 1;
        }
    }
}

/// Computes percentile `p` in `[0.0, 1.0]` over `samples[skip..]`, returning `0.0` when empty.
#[must_use]
pub fn tail_percentile(samples: &mut [f64], skip: usize, p: f64) -> f64 {
    let start = skip.min(samples.len());
    let slice = &mut samples[start..];
    if slice.is_empty() {
        return 0.0;
    }
    slice.sort_by(f64::total_cmp);
    let last = slice.len() - 1;
    // Sample count and clamped p in [0.0, 1.0] fit cleanly in f64 and usize.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let idx = ((last as f64) * p.clamp(0.0, 1.0)).round() as usize;
    slice[idx.min(last)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::{PlaybackError, SourceId, VPath};

    fn secs(s: i64) -> MediaTime {
        MediaTime::from_millis(s * 1_000).unwrap()
    }

    #[test]
    fn space_toggles_play_and_pause_ignoring_repeats() {
        let mut viewer = Viewer::default();
        assert_eq!(
            viewer.key_down(Key::Space, false),
            vec![Action::Send(Command::Play)]
        );
        assert!(viewer.key_down(Key::Space, true).is_empty());
        assert!(viewer.key_up(Key::Space).is_empty());

        for active in [
            PlayerState::Playing,
            PlayerState::Opening,
            PlayerState::Buffering,
            PlayerState::Seeking,
        ] {
            viewer.on_event(&PlayerEvent::State(active));
            assert_eq!(
                viewer.key_down(Key::Space, false),
                vec![Action::Send(Command::Pause)]
            );
            assert!(viewer.key_down(Key::Space, true).is_empty());
        }

        for inactive in [
            PlayerState::Paused,
            PlayerState::Idle,
            PlayerState::Ended,
            PlayerState::Error(PlaybackError::Failed),
        ] {
            viewer.on_event(&PlayerEvent::State(inactive));
            assert_eq!(
                viewer.key_down(Key::Space, false),
                vec![Action::Send(Command::Play)]
            );
        }
    }

    #[test]
    fn right_and_left_scrub_on_repeat_and_seek_on_release_clamped_to_bounds() {
        let mut viewer = Viewer::new();
        viewer.set_duration(Some(secs(25)));
        viewer.on_event(&PlayerEvent::Position(secs(10)));

        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(20)))]
        );
        assert_eq!(
            viewer.key_down(Key::Right, true),
            vec![Action::Send(Command::Scrub(secs(25)))]
        );
        assert_eq!(
            viewer.key_down(Key::Right, true),
            vec![Action::Send(Command::Scrub(secs(25)))]
        );
        // Stale position update while holding key must not rewind target.
        viewer.on_event(&PlayerEvent::Position(secs(10)));
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(25)))]
        );
        // Second release without a press sends nothing.
        assert!(viewer.key_up(Key::Right).is_empty());

        // Seeking left clamps at 0.
        viewer.on_event(&PlayerEvent::Picture);
        viewer.on_event(&PlayerEvent::Position(secs(8)));
        assert_eq!(
            viewer.key_down(Key::Left, false),
            vec![Action::Send(Command::Scrub(MediaTime::ZERO))]
        );
        assert_eq!(
            viewer.key_up(Key::Left),
            vec![Action::Send(Command::Seek(MediaTime::ZERO))]
        );
    }

    #[test]
    fn repeated_taps_accumulate_from_last_target_not_stale_position() {
        let mut viewer = Viewer::new();
        viewer.set_duration(Some(secs(120)));
        viewer.on_event(&PlayerEvent::Position(secs(30)));

        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(40)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(40)))]
        );
        // Stale position arrives before the seek's Picture event.
        viewer.on_event(&PlayerEvent::Position(secs(30)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(50)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(50)))]
        );

        // Once Picture arrives, position adopts the seek target even before a new Position event.
        viewer.on_event(&PlayerEvent::Picture);
        assert_eq!(
            viewer.key_down(Key::Left, false),
            vec![Action::Send(Command::Scrub(secs(40)))]
        );
        // Picture while still holding does not clear Holding state.
        viewer.on_event(&PlayerEvent::Picture);
        assert_eq!(
            viewer.key_up(Key::Left),
            vec![Action::Send(Command::Seek(secs(40)))]
        );
        // Opening or Idle resets pending scrub state.
        viewer.on_event(&PlayerEvent::State(PlayerState::Opening));
        assert!(viewer.key_up(Key::Left).is_empty());
        viewer.on_event(&PlayerEvent::Position(secs(15)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(25)))]
        );
        viewer.on_event(&PlayerEvent::State(PlayerState::Idle));
        assert!(viewer.key_up(Key::Right).is_empty());

        // Without a known duration, right seeks forward without upper clamp.
        viewer.set_duration(None);
        viewer.on_event(&PlayerEvent::Position(secs(10)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(20)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(20)))]
        );
    }

    #[test]
    fn escape_stops_and_closes_and_other_keys_do_nothing() {
        let mut viewer = Viewer::new();
        assert_eq!(
            viewer.key_down(Key::Escape, false),
            vec![Action::Send(Command::Stop), Action::Close]
        );
        assert!(viewer.key_down(Key::Escape, true).is_empty());
        assert!(viewer.key_up(Key::Escape).is_empty());
        assert!(viewer.key_down(Key::Other, false).is_empty());
        assert!(viewer.key_up(Key::Other).is_empty());
        viewer.on_event(&PlayerEvent::SoundOutput { available: true });
    }

    #[test]
    fn first_size_fits_display_aspect_within_eighty_percent_of_work_area() {
        assert_eq!(
            Viewer::first_size((3840, 2160), (1, 1), (2560, 1600)),
            (2048, 1152)
        );
        assert_eq!(
            Viewer::first_size((720, 576), (64, 45), (2560, 1600)),
            (1024, 576)
        );
        assert_eq!(
            Viewer::first_size((720, 576), (0, 1), (2560, 1600)),
            (720, 576)
        );
        assert_eq!(
            Viewer::first_size((720, 576), (1, 0), (2560, 1600)),
            (720, 576)
        );
        assert_eq!(
            Viewer::first_size((720, 480), (8, 9), (2560, 1600)),
            (720, 540)
        );
        // Odd rounding: 100 * 3 / 2 = 150, 101 * 3 / 2 = 151.5 -> rounds half-up to 152.
        assert_eq!(
            Viewer::first_size((101, 100), (3, 2), (2560, 1600)),
            (152, 100)
        );
        assert_eq!(
            Viewer::first_size((1080, 1920), (1, 1), (2560, 1600)),
            (720, 1280)
        );
        assert_eq!(
            Viewer::first_size((0, 100), (1, 1), (2560, 1600)),
            (2048, 1280)
        );
        assert_eq!(
            Viewer::first_size((100, 0), (1, 1), (2560, 1600)),
            (2048, 1280)
        );
        assert_eq!(Viewer::first_size((640, 360), (1, 1), (0, 100)), (640, 360));
        assert_eq!(Viewer::first_size((640, 360), (1, 1), (100, 0)), (640, 360));
        assert_eq!(Viewer::first_size((0, 0), (1, 1), (0, 100)), (1280, 720));
        assert_eq!(Viewer::first_size((0, 0), (1, 1), (100, 0)), (1280, 720));
        assert_eq!(
            Viewer::first_size((2048, 1280), (1, 1), (2560, 1600)),
            (2048, 1280)
        );
        assert_eq!(
            Viewer::first_size((2049, 1280), (1, 1), (2560, 1600)),
            (2048, 1279)
        );
        assert_eq!(
            Viewer::first_size((2048, 1281), (1, 1), (2560, 1600)),
            (2046, 1280)
        );
    }

    #[test]
    fn display_time_adds_one_refresh_period_or_sixty_hz_default() {
        let now = Instant::now();
        let at_165 = Viewer::display_time(now, Some(165_000));
        let delta_165 = at_165.duration_since(now);
        assert_eq!(delta_165, Duration::from_nanos(6_060_606));

        let at_default = Viewer::display_time(now, None);
        assert_eq!(
            at_default.duration_since(now),
            Duration::from_nanos(16_666_666)
        );
        assert_eq!(
            Viewer::display_time(now, Some(0)).duration_since(now),
            Duration::from_nanos(16_666_666)
        );
    }

    #[test]
    fn redraw_and_error_dedup_follow_playback_state() {
        let mut viewer = Viewer::new();
        assert!(!viewer.should_redraw(false));
        assert!(viewer.should_redraw(true));

        for active in [
            PlayerState::Playing,
            PlayerState::Opening,
            PlayerState::Buffering,
            PlayerState::Seeking,
        ] {
            viewer.on_event(&PlayerEvent::State(active));
            assert!(viewer.should_redraw(false));
        }
        for inactive in [
            PlayerState::Paused,
            PlayerState::Idle,
            PlayerState::Ended,
            PlayerState::Error(PlaybackError::Failed),
        ] {
            viewer.on_event(&PlayerEvent::State(inactive));
            assert!(!viewer.should_redraw(false));
            assert!(viewer.should_redraw(true));
        }

        assert!(viewer.should_log_error(RenderError::UnsupportedFormat));
        assert!(!viewer.should_log_error(RenderError::UnsupportedFormat));
        assert!(viewer.should_log_error(RenderError::PlaneMismatch { plane: 0 }));
        assert!(!viewer.should_log_error(RenderError::PlaneMismatch { plane: 1 }));
        viewer.clear_render_error();
        assert!(viewer.should_log_error(RenderError::PlaneMismatch { plane: 0 }));
    }

    #[test]
    fn awaiting_picture_clears_on_audio_only_seek_end_and_error() {
        let mut viewer = Viewer::new();
        viewer.set_duration(Some(secs(120)));
        viewer.on_event(&PlayerEvent::Position(secs(10)));

        // Stale Playing before Seeking does not clear pending target.
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(20)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(20)))]
        );
        viewer.on_event(&PlayerEvent::State(PlayerState::Playing));
        viewer.on_event(&PlayerEvent::Position(secs(11)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(30)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(30)))]
        );

        // Audio-only seek settles on Seeking -> Playing without Picture.
        viewer.on_event(&PlayerEvent::State(PlayerState::Seeking));
        viewer.on_event(&PlayerEvent::State(PlayerState::Playing));
        viewer.on_event(&PlayerEvent::Position(secs(55)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(65)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(65)))]
        );

        // Audio-only paused seek settles on Seeking -> Paused and preserves target.
        viewer.on_event(&PlayerEvent::State(PlayerState::Seeking));
        viewer.on_event(&PlayerEvent::State(PlayerState::Paused));
        assert_eq!(
            viewer.key_down(Key::Left, false),
            vec![Action::Send(Command::Scrub(secs(55)))]
        );
        assert_eq!(
            viewer.key_up(Key::Left),
            vec![Action::Send(Command::Seek(secs(55)))]
        );

        // Seeking into Ended clears pending scrub state.
        viewer.on_event(&PlayerEvent::State(PlayerState::Ended));
        viewer.on_event(&PlayerEvent::Position(MediaTime::ZERO));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(10)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(10)))]
        );

        // Seeking into Error clears pending scrub state.
        viewer.on_event(&PlayerEvent::State(PlayerState::Error(
            PlaybackError::Failed,
        )));
        viewer.on_event(&PlayerEvent::Position(secs(5)));
        assert_eq!(
            viewer.key_down(Key::Right, false),
            vec![Action::Send(Command::Scrub(secs(15)))]
        );
        assert_eq!(
            viewer.key_up(Key::Right),
            vec![Action::Send(Command::Seek(secs(15)))]
        );
    }

    #[test]
    fn warmup_skip_and_tail_percentile_handle_bounds_and_sorting() {
        assert_eq!(warmup_skip(0), 0);
        assert_eq!(warmup_skip(20), 0);
        assert_eq!(warmup_skip(21), 10);

        assert!((tail_percentile(&mut [], 0, 0.50) - 0.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut [5.0, 1.0], 2, 0.50) - 0.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut [5.0, 1.0], 5, 0.50) - 0.0).abs() < f64::EPSILON);

        let mut samples = [99.0, 88.0, 4.0, 1.0, 3.0, 2.0, 5.0];
        assert!((tail_percentile(&mut samples, 2, -0.5) - 1.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut samples, 2, 0.0) - 1.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut samples, 2, 0.50) - 3.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut samples, 2, 0.75) - 4.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut samples, 2, 1.0) - 5.0).abs() < f64::EPSILON);
        assert!((tail_percentile(&mut samples, 2, 1.5) - 5.0).abs() < f64::EPSILON);
    }

    #[test]
    fn subtitle_uploads_are_counted_by_their_way_and_time() {
        let mut uploads = SubtitleUploads::default();
        for (staged, millis) in [
            (true, 0),
            (false, 10),
            (false, 1_000),
            (false, 1_001),
            (false, 5_000),
            (true, 2_000),
            (true, 3_000),
        ] {
            uploads.count(staged, Duration::from_millis(millis));
        }
        let expected = SubtitleUploads {
            staged: 3,
            direct: 4,
            late_direct: 2,
        };
        assert_eq!(uploads, expected);
    }

    #[test]
    fn parse_args_handles_file_measure_no_hw_and_errors() {
        let parse = |raw: &[&str]| parse_args(raw.iter().map(OsString::from));

        assert_eq!(parse(&[]), Err(CliError::MissingFile));
        assert_eq!(
            parse(&["clip.mkv"]),
            Ok(CliArgs {
                file: OsString::from("clip.mkv"),
                measure_secs: None,
                no_hw: false,
                glow: GlowLevel::Off,
                glass: false,
            })
        );
        assert_eq!(
            parse(&["clip.mkv", "--no-hw", "--measure", "8"]),
            Ok(CliArgs {
                file: OsString::from("clip.mkv"),
                measure_secs: Some(8),
                no_hw: true,
                glow: GlowLevel::Off,
                glass: false,
            })
        );
        assert_eq!(
            parse(&["clip.mkv", "--measure", "12", "--no-hw"]),
            Ok(CliArgs {
                file: OsString::from("clip.mkv"),
                measure_secs: Some(12),
                no_hw: true,
                glow: GlowLevel::Off,
                glass: false,
            })
        );
        assert_eq!(
            parse(&["clip.mkv", "--measure"]),
            Err(CliError::InvalidMeasure)
        );
        assert_eq!(
            parse(&["clip.mkv", "--measure", "nope"]),
            Err(CliError::InvalidMeasure)
        );
        assert_eq!(
            parse(&["clip.mkv", "--bogus"]),
            Err(CliError::UnknownOption)
        );
    }

    #[test]
    fn parse_args_parses_each_glow_level_and_rejects_a_bad_one() {
        let parse = |raw: &[&str]| parse_args(raw.iter().map(OsString::from));
        for (name, glow) in [
            ("off", GlowLevel::Off),
            ("subtle", GlowLevel::Subtle),
            ("balanced", GlowLevel::Balanced),
            ("vivid", GlowLevel::Vivid),
            ("max", GlowLevel::Max),
        ] {
            assert_eq!(
                parse(&["clip.mkv", "--glow", name]),
                Ok(CliArgs {
                    file: OsString::from("clip.mkv"),
                    measure_secs: None,
                    no_hw: false,
                    glow,
                    glass: false,
                })
            );
        }
        assert_eq!(parse(&["clip.mkv", "--glow"]), Err(CliError::InvalidGlow));
        assert_eq!(
            parse(&["clip.mkv", "--glow", "bogus"]),
            Err(CliError::InvalidGlow)
        );
        assert_eq!(
            parse(&["clip.mkv", "--glow", "Balanced"]),
            Err(CliError::InvalidGlow)
        );
    }

    #[test]
    fn parse_args_accepts_glass_and_combines_all_flags_in_any_order() {
        let parse = |raw: &[&str]| parse_args(raw.iter().map(OsString::from));
        assert_eq!(
            parse(&["clip.mkv", "--glass"]),
            Ok(CliArgs {
                file: OsString::from("clip.mkv"),
                measure_secs: None,
                no_hw: false,
                glow: GlowLevel::Off,
                glass: true,
            })
        );
        let expected = CliArgs {
            file: OsString::from("clip.mkv"),
            measure_secs: Some(8),
            no_hw: true,
            glow: GlowLevel::Balanced,
            glass: true,
        };
        assert_eq!(
            parse(&[
                "clip.mkv",
                "--glow",
                "balanced",
                "--glass",
                "--measure",
                "8",
                "--no-hw",
            ]),
            Ok(expected.clone())
        );
        assert_eq!(
            parse(&[
                "clip.mkv",
                "--no-hw",
                "--measure",
                "8",
                "--glass",
                "--glow",
                "balanced",
            ]),
            Ok(expected)
        );
    }

    #[test]
    fn the_video_texture_is_drawn_for_a_new_picture_texture_or_failed_draw() {
        assert!(!needs_draw(false, false, false, true, false, false));
        assert!(needs_draw(true, false, false, true, false, false));
        assert!(needs_draw(false, false, true, true, false, false));
        assert!(needs_draw(false, false, false, false, false, false));
    }

    #[test]
    fn starts_with_glow_off_peak_on_glass_hidden() {
        let viewer = Viewer::new();
        let settings = viewer.render_settings();
        assert_eq!(
            settings,
            RenderSettings {
                ambient: 0.0,
                dynamic_peak: true,
                glass: false,
            }
        );
        assert_eq!(title_suffix(settings), "");
    }

    #[test]
    fn starts_from_the_startup_glow_level_and_glass_state() {
        for (glow, expected_ambient) in [
            (GlowLevel::Off, 0.0),
            (GlowLevel::Subtle, 0.3),
            (GlowLevel::Balanced, 0.5),
            (GlowLevel::Vivid, 0.75),
            (GlowLevel::Max, 1.0),
        ] {
            for glass in [false, true] {
                let viewer = Viewer::with_startup(glow, glass);
                let settings = viewer.render_settings();
                assert!((settings.ambient - expected_ambient).abs() < f32::EPSILON);
                assert!(settings.dynamic_peak);
                assert_eq!(settings.glass, glass);
            }
        }

        // `A` cycles on from the chosen level and wraps after Max.
        let mut viewer = Viewer::with_startup(GlowLevel::Balanced, false);
        assert_eq!(viewer.key_down(Key::Ambient, false), vec![Action::Redraw]);
        assert!((viewer.render_settings().ambient - 0.75).abs() < f32::EPSILON);
        assert_eq!(viewer.key_down(Key::Ambient, false), vec![Action::Redraw]);
        assert!((viewer.render_settings().ambient - 1.0).abs() < f32::EPSILON);
        assert_eq!(viewer.key_down(Key::Ambient, false), vec![Action::Redraw]);
        assert!(viewer.render_settings().ambient.abs() < f32::EPSILON);

        // `G` toggles from the chosen state.
        let mut viewer = Viewer::with_startup(GlowLevel::Off, true);
        assert_eq!(viewer.key_down(Key::Glass, false), vec![Action::Redraw]);
        assert!(!viewer.render_settings().glass);
        assert_eq!(viewer.key_down(Key::Glass, false), vec![Action::Redraw]);
        assert!(viewer.render_settings().glass);
    }

    #[test]
    fn a_cycles_ambient_levels() {
        let mut viewer = Viewer::new();
        assert!(viewer.render_settings().ambient.abs() < f32::EPSILON);
        for level in [0.3, 0.5, 0.75, 1.0, 0.0] {
            assert_eq!(viewer.key_down(Key::Ambient, false), vec![Action::Redraw]);
            let settings = viewer.render_settings();
            assert!((settings.ambient - level).abs() < f32::EPSILON);
            assert!(viewer.key_down(Key::Ambient, true).is_empty());
            assert_eq!(viewer.render_settings(), settings);
            assert!(viewer.key_up(Key::Ambient).is_empty());
        }
    }

    #[test]
    fn d_toggles_dynamic_peak_and_title() {
        let mut viewer = Viewer::new();
        assert_eq!(title_suffix(viewer.render_settings()), "");
        assert_eq!(
            viewer.key_down(Key::DynamicPeak, false),
            vec![Action::Redraw]
        );
        let settings = viewer.render_settings();
        assert!(!settings.dynamic_peak);
        assert_eq!(title_suffix(settings), " (dynamic peak off)");
        assert!(viewer.key_down(Key::DynamicPeak, true).is_empty());
        assert_eq!(viewer.render_settings(), settings);
        assert!(viewer.key_up(Key::DynamicPeak).is_empty());
        assert_eq!(
            viewer.key_down(Key::DynamicPeak, false),
            vec![Action::Redraw]
        );
        let settings = viewer.render_settings();
        assert!(settings.dynamic_peak);
        assert_eq!(title_suffix(settings), "");
    }

    #[test]
    fn g_toggles_glass() {
        let mut viewer = Viewer::new();
        assert!(!viewer.render_settings().glass);
        assert_eq!(viewer.key_down(Key::Glass, false), vec![Action::Redraw]);
        let settings = viewer.render_settings();
        assert!(settings.glass);
        assert!(viewer.key_down(Key::Glass, true).is_empty());
        assert_eq!(viewer.render_settings(), settings);
        assert!(viewer.key_up(Key::Glass).is_empty());
        assert_eq!(viewer.key_down(Key::Glass, false), vec![Action::Redraw]);
        assert!(!viewer.render_settings().glass);
    }

    #[test]
    fn glass_sigma_follows_scale_factor() {
        assert!((glass_sigma_px(1.0) - 24.0).abs() < f32::EPSILON);
        assert!((glass_sigma_px(2.5) - 60.0).abs() < f32::EPSILON);
    }

    #[test]
    fn glass_sigma_is_none_when_hidden() {
        let hidden = RenderSettings {
            ambient: 0.0,
            dynamic_peak: true,
            glass: false,
        };
        assert!(hidden.glass_sigma_px(2.5).is_none());
        let shown = RenderSettings {
            glass: true,
            ..hidden
        };
        assert!((shown.glass_sigma_px(1.0).unwrap() - 24.0).abs() < f32::EPSILON);
        assert!((shown.glass_sigma_px(2.5).unwrap() - 60.0).abs() < f32::EPSILON);
    }

    #[test]
    fn glass_panel_clip_rounds_and_ends_at_right_edge() {
        assert_eq!(glass_panel_clip(640), (427, 213));
        assert_eq!(glass_panel_clip(480), (320, 160));
        assert_eq!(glass_panel_clip(1), (1, 0));
        assert_eq!(glass_panel_clip(0), (0, 0));
        for glass_width in 0_u32..=2048 {
            let (x, clip_width) = glass_panel_clip(glass_width);
            assert!(x >= 0);
            assert!(clip_width >= 0);
            assert_eq!(x + clip_width, i32::try_from(glass_width).unwrap());
        }
    }

    #[test]
    fn needs_draw_on_settings_change_or_pending_readback() {
        assert!(!needs_draw(false, false, false, true, false, false));
        assert!(needs_draw(false, false, false, true, true, false));
        assert!(needs_draw(false, false, false, true, false, true));
        assert!(needs_draw(false, false, false, true, true, true));
    }

    #[test]
    fn a_subtitle_change_alone_needs_a_draw() {
        assert!(needs_draw(false, true, false, true, false, false));
        assert!(!needs_draw(false, false, false, true, false, false));
    }

    fn track(id: u32, kind: TrackKind, language: Option<&str>) -> Track {
        Track {
            id: TrackId(id),
            kind,
            language: language.map(str::to_owned),
            title: None,
            default: false,
            forced: false,
            hearing_impaired: false,
            source: TrackSource::Embedded(vec![Some(id)]),
        }
    }

    fn viewer_with_tracks() -> Viewer {
        let mut viewer = Viewer::new();
        viewer.set_tracks(&[
            track(1, TrackKind::Audio, Some("en")),
            track(3, TrackKind::Subtitle, Some("en")),
            Track {
                hearing_impaired: true,
                ..track(4, TrackKind::Subtitle, Some("en"))
            },
            Track {
                forced: true,
                source: TrackSource::Sidecar(
                    VPath::new(SourceId(1), "film.de.forced.srt").unwrap(),
                ),
                ..track(7, TrackKind::Subtitle, Some("de"))
            },
        ]);
        viewer
    }

    fn selected(id: Option<u32>) -> Vec<Action> {
        vec![
            Action::Send(Command::SelectTrack {
                kind: TrackKind::Subtitle,
                id: id.map(TrackId),
            }),
            Action::Redraw,
        ]
    }

    fn playing(subtitle: Option<u32>) -> PlayerEvent {
        PlayerEvent::Tracks {
            video: Some(TrackId(0)),
            audio: Some(TrackId(1)),
            subtitle: subtitle.map(TrackId),
        }
    }

    fn failed(id: u32) -> PlayerEvent {
        PlayerEvent::TrackFailed {
            id: TrackId(id),
            error: PlaybackError::InvalidData,
        }
    }

    #[test]
    fn c_cycles_off_and_every_subtitle_track() {
        let mut viewer = viewer_with_tracks();
        for id in [Some(3), Some(4), Some(7), None, Some(3)] {
            assert_eq!(viewer.key_down(Key::Subtitles, false), selected(id));
            assert!(viewer.key_up(Key::Subtitles).is_empty());
        }
        viewer.on_event(&playing(Some(4)));
        assert_eq!(viewer.key_down(Key::Subtitles, false), selected(Some(7)));
        viewer.on_event(&playing(Some(99)));
        assert_eq!(viewer.key_down(Key::Subtitles, false), selected(Some(3)));
    }

    #[test]
    fn c_without_subtitle_tracks_does_nothing() {
        let mut viewer = Viewer::new();
        viewer.set_tracks(&[track(1, TrackKind::Audio, Some("en"))]);
        assert!(viewer.key_down(Key::Subtitles, false).is_empty());
        assert_eq!(viewer.subtitle_title(), "");
    }

    fn viewer_with_two_sounds() -> Viewer {
        let mut viewer = Viewer::new();
        viewer.set_tracks(&[
            track(0, TrackKind::Video, None),
            track(1, TrackKind::Audio, Some("en")),
            track(2, TrackKind::Audio, None),
            track(3, TrackKind::Subtitle, Some("en")),
        ]);
        viewer
    }

    fn heard(id: u32) -> Vec<Action> {
        vec![
            Action::Send(Command::SelectTrack {
                kind: TrackKind::Audio,
                id: Some(TrackId(id)),
            }),
            Action::Redraw,
        ]
    }

    fn sounding(audio: Option<u32>) -> PlayerEvent {
        PlayerEvent::Tracks {
            video: Some(TrackId(0)),
            audio: audio.map(TrackId),
            subtitle: Some(TrackId(3)),
        }
    }

    #[test]
    fn t_cycles_the_audio_tracks_without_off() {
        let mut viewer = viewer_with_two_sounds();
        viewer.on_event(&sounding(Some(1)));
        for id in [2, 1, 2] {
            assert_eq!(viewer.key_down(Key::Audio, false), heard(id));
            assert!(viewer.key_down(Key::Audio, true).is_empty());
            assert!(viewer.key_up(Key::Audio).is_empty());
        }
        viewer.on_event(&sounding(Some(1)));
        assert_eq!(viewer.key_down(Key::Audio, false), heard(2));
        viewer.on_event(&sounding(None));
        assert_eq!(viewer.key_down(Key::Audio, false), heard(1));
    }

    #[test]
    fn t_with_one_or_no_audio_track_does_nothing() {
        for tracks in [
            vec![track(3, TrackKind::Subtitle, Some("en"))],
            vec![
                track(1, TrackKind::Audio, Some("en")),
                track(3, TrackKind::Subtitle, Some("en")),
            ],
        ] {
            let mut viewer = Viewer::new();
            viewer.set_tracks(&tracks);
            viewer.on_event(&sounding(Some(1)));
            assert!(viewer.key_down(Key::Audio, false).is_empty());
            assert_eq!(viewer.audio_title(), "");
        }
    }

    #[test]
    fn the_title_names_the_audio_track_when_there_is_a_choice() {
        let mut viewer = viewer_with_two_sounds();
        assert_eq!(viewer.audio_title(), "");
        viewer.on_event(&sounding(Some(1)));
        assert_eq!(viewer.audio_title(), " (audio 1/2 en)");
        // The key press shows at once, before the player answers.
        viewer.key_down(Key::Audio, false);
        assert_eq!(viewer.audio_title(), " (audio 2/2 und)");
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/1 en)");

        viewer.on_event(&failed(1));
        assert_eq!(viewer.audio_title(), " (audio 2/2 und)");
        viewer.on_event(&failed(2));
        viewer.on_event(&failed(3));
        assert_eq!(viewer.audio_title(), " (audio 2/2 und, failed)");
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/1 en, failed)");
        // Another audio track leaves the failure of the subtitles, and coming back tries again.
        viewer.key_down(Key::Audio, false);
        assert_eq!(viewer.audio_title(), " (audio 1/2 en)");
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/1 en, failed)");
        viewer.key_down(Key::Audio, false);
        assert_eq!(viewer.audio_title(), " (audio 2/2 und)");
    }

    #[test]
    fn brackets_shift_by_100_ms() {
        let mut viewer = viewer_with_tracks();
        for (key, repeat, millis) in [
            (Key::DelayUp, false, 100),
            (Key::DelayUp, true, 200),
            (Key::DelayDown, false, 100),
            (Key::DelayDown, false, 0),
            (Key::DelayDown, true, -100),
        ] {
            let delay = MediaTime::from_millis(millis).unwrap();
            assert_eq!(
                viewer.key_down(key, repeat),
                vec![
                    Action::Send(Command::SetSubtitleDelay(delay)),
                    Action::Redraw
                ]
            );
            assert!(viewer.key_up(key).is_empty());
        }
    }

    #[test]
    fn style_keys_send_the_whole_style() {
        use SubtitleBackground::{Box, Outline};
        use SubtitleColour::{White, Yellow};
        use SubtitleSize::{Large, Medium, Small};

        let mut viewer = Viewer::new();
        for (key, size, colour, background) in [
            (Key::SubtitleSize, Large, White, Outline),
            (Key::SubtitleSize, Small, White, Outline),
            (Key::SubtitleSize, Medium, White, Outline),
            (Key::SubtitleColour, Medium, Yellow, Outline),
            (Key::SubtitleBackground, Medium, Yellow, Box),
            (Key::SubtitleColour, Medium, White, Box),
            (Key::SubtitleBackground, Medium, White, Outline),
        ] {
            let style = TextStyle {
                size,
                colour,
                background,
            };
            assert_eq!(
                viewer.key_down(key, false),
                vec![Action::Send(Command::SetSubtitleStyle(style))]
            );
            assert!(viewer.key_up(key).is_empty());
        }
        let mut viewer = viewer_with_tracks();
        for key in [
            Key::Subtitles,
            Key::SubtitleSize,
            Key::SubtitleColour,
            Key::SubtitleBackground,
        ] {
            assert!(viewer.key_down(key, true).is_empty());
        }
    }

    #[test]
    fn the_title_names_the_subtitles() {
        let mut viewer = viewer_with_tracks();
        assert_eq!(viewer.subtitle_title(), " (subtitles off)");
        for (id, title) in [
            (3, " (subtitles 1/3 en)"),
            (4, " (subtitles 2/3 en SDH)"),
            (7, " (subtitles 3/3 de forced sidecar)"),
        ] {
            viewer.on_event(&playing(Some(id)));
            assert_eq!(viewer.subtitle_title(), title);
        }

        viewer.on_event(&playing(Some(3)));
        viewer.key_down(Key::DelayDown, false);
        viewer.key_down(Key::DelayDown, true);
        assert_eq!(
            viewer.subtitle_title(),
            " (subtitles 1/3 en, delay -200 ms)"
        );
        viewer.key_down(Key::DelayUp, false);
        viewer.key_down(Key::DelayUp, false);

        viewer.on_event(&failed(1));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en)");
        viewer.on_event(&failed(3));
        viewer.on_event(&failed(1));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en, failed)");
        // Cycling back to the track retries it, so the old failure is gone.
        for title in [
            " (subtitles 2/3 en SDH)",
            " (subtitles 3/3 de forced sidecar)",
            " (subtitles off)",
            " (subtitles 1/3 en)",
        ] {
            viewer.key_down(Key::Subtitles, false);
            assert_eq!(viewer.subtitle_title(), title);
        }

        viewer.set_tracks(&[track(3, TrackKind::Subtitle, None)]);
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/1 und)");
    }

    #[test]
    fn the_title_shows_the_delay_when_off_later_or_failed() {
        let mut viewer = viewer_with_tracks();
        viewer.key_down(Key::DelayUp, false);
        assert_eq!(viewer.subtitle_title(), " (subtitles off, delay 100 ms)");
        viewer.on_event(&playing(Some(3)));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en, delay 100 ms)");
        viewer.on_event(&failed(3));
        assert_eq!(
            viewer.subtitle_title(),
            " (subtitles 1/3 en, delay 100 ms, failed)"
        );
    }

    #[test]
    fn a_failure_of_another_subtitle_track_changes_nothing() {
        let mut viewer = viewer_with_tracks();
        viewer.on_event(&playing(Some(3)));
        viewer.on_event(&failed(4));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en)");
        viewer.on_event(&playing(Some(4)));
        assert_eq!(viewer.subtitle_title(), " (subtitles 2/3 en SDH)");
        viewer.on_event(&playing(Some(3)));
        viewer.on_event(&failed(3));
        viewer.on_event(&failed(4));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en, failed)");
    }

    #[test]
    fn a_change_of_track_forgets_the_failure() {
        let mut viewer = viewer_with_tracks();
        viewer.on_event(&playing(Some(3)));
        viewer.on_event(&failed(3));
        viewer.on_event(&playing(Some(3)));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en, failed)");
        viewer.on_event(&playing(None));
        viewer.on_event(&playing(Some(3)));
        assert_eq!(viewer.subtitle_title(), " (subtitles 1/3 en)");
    }

    #[test]
    fn a_track_that_is_not_listed_shows_no_failure() {
        let mut viewer = viewer_with_tracks();
        viewer.on_event(&playing(Some(99)));
        viewer.on_event(&failed(99));
        assert_eq!(viewer.subtitle_title(), " (subtitles off)");
    }
}
