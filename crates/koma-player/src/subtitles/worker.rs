//! The thread that draws subtitles ahead of the pictures.
//!
//! *Cue time* is the picture time minus the delay: every comparison with a time of a packet or a cue uses it. The
//! geometry of the video and the changes in the canvas queue use picture times.

use std::iter;
use std::mem;
use std::sync::Arc;
use std::time::Duration;

use koma_core::{Interrupt, MediaTime, Playable, PlaybackError, TextStyle, TrackId, VPath};
use koma_render::{SubtitleSlot, SubtitleStaging, wgpu};
use koma_subs::{Change, FfiError, RendererConfig, Session, SubtitleCanvas, VideoColour};

use super::bitmap::{Bitmaps, Supply};
use super::queue::{CanvasChange, CanvasQueue};
use super::store::SubtitleStore;
use super::text::{self, Arrived, Fed, Feeding, Sources};
use super::{SubtitleSource, VideoGeometry, layout};
use crate::decode::playback_error;
use crate::demux::Opener;
use crate::frames::{FrameQueue, Upcoming};
use crate::picture::subtitle_image;
use crate::worker::{Step, Worker};

/// How long the thread sleeps without work. Commands, pictures, canvases and packets wake it.
const REST: Duration = Duration::from_hours(1);

/// What the engine asks of the subtitle thread.
pub(crate) enum SubtitleCommand {
    /// A film, whose subtitles the store takes. Nothing is selected, and nothing is published.
    Film {
        number: u32,
        playable: Arc<Playable>,
        store: Arc<SubtitleStore>,
    },
    /// The track to show, if any.
    Select(Option<TrackId>),
    /// How much later than their times the subtitles show.
    Delay(MediaTime),
    /// The style of subtitles that have none of their own.
    Style(TextStyle),
    /// The size of the surface the picture is shown in.
    Output((u32, u32)),
    /// The film is closed.
    Close,
}

/// What the subtitle thread tells the engine.
#[derive(Debug, PartialEq)]
pub(crate) enum SubtitleNote {
    /// A change that has to be seen now is in the queue.
    Changed,
    /// The track cannot be shown.
    Failed {
        number: u32,
        track: TrackId,
        error: PlaybackError,
    },
}

/// The subtitle thread's work.
pub(crate) struct SubtitleWorker {
    frames: Arc<FrameQueue>,
    canvases: Arc<CanvasQueue>,
    /// Opens the sidecars.
    opener: Opener,
    /// Stops their reads.
    interrupt: Interrupt,
    tell: Box<dyn Fn(SubtitleNote) + Send>,
    delay: MediaTime,
    style: TextStyle,
    output: Option<(u32, u32)>,
    film: Option<Film>,
    selected: Option<Selected>,
    screen: Screen,
    /// The device to stage canvases on, if any.
    staging_device: Option<wgpu::Device>,
    /// The upload buffers, and the size of the canvases they are for. Made for the first canvas.
    ring: Option<((u32, u32), SubtitleStaging)>,
}

struct Film {
    number: u32,
    playable: Arc<Playable>,
    store: Arc<SubtitleStore>,
    sources: Sources,
    renderer: Option<Renderer>,
}

/// The `libass` session, and what it is configured for.
struct Renderer {
    session: Session,
    config: RendererConfig,
    made_for: (VideoGeometry, Option<(u32, u32)>),
}

struct Selected {
    track: TrackId,
    /// `None` when the track has to be loaded.
    fed: Option<Fed>,
    /// An error of this selection was told.
    told: bool,
    /// Drawing failed. A new output size tries again.
    failed: bool,
    /// What was decoded of a bitmap track.
    bitmaps: Bitmaps,
}

/// What the track of a part gives, and so how it is drawn.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Gives {
    /// Lines for `libass`.
    #[default]
    Lines,
    /// Pictures.
    Bitmaps,
}

/// What the canvas queue was given, and what it needs next.
#[derive(Default)]
struct Screen {
    /// A canvas was published since the last blank. One may still be on the screen, because a change that clears it
    /// can be dropped from the queue before it is taken.
    drawn: bool,
    /// What waits is wrong: drop it and draw all pictures again.
    redraw: bool,
    /// The next render is published whether it differs or not.
    forced: bool,
    /// The epoch of the pictures drawn.
    epoch: u32,
    /// The video of the first picture to draw.
    geometry: Option<VideoGeometry>,
    /// The time of the last picture drawn.
    last: Option<MediaTime>,
    /// A canvas that no change needed.
    held: Option<SubtitleCanvas>,
    /// What the track of the part on the screen gives.
    gives: Gives,
    /// The start of the bitmap cue drawn last.
    cue: Option<MediaTime>,
}

impl SubtitleWorker {
    /// A worker that draws for the pictures of `frames` into `canvases`. It reads sidecars with `opener`, and their
    /// reads stop with `interrupt`. With a `staging_device` it also puts each canvas into an upload buffer.
    pub(crate) fn new(
        frames: Arc<FrameQueue>,
        canvases: Arc<CanvasQueue>,
        opener: Opener,
        interrupt: Interrupt,
        staging_device: Option<wgpu::Device>,
        tell: impl Fn(SubtitleNote) + Send + 'static,
    ) -> Self {
        Self {
            frames,
            canvases,
            opener,
            interrupt,
            tell: Box::new(tell),
            delay: MediaTime::ZERO,
            style: TextStyle::default(),
            output: None,
            film: None,
            selected: None,
            screen: Screen::default(),
            staging_device,
            ring: None,
        }
    }

    fn cue(&self, picture: MediaTime) -> MediaTime {
        MediaTime::from_nanos(picture.as_nanos().saturating_sub(self.delay.as_nanos()))
    }

    /// Publishes that nothing shows, on whatever picture is on: it can be of another epoch than the queue of pictures.
    fn publish_blank(&mut self) {
        self.canvases.clear();
        self.screen.drawn = false;
        (self.tell)(SubtitleNote::Changed);
    }

    /// Draws the next picture for the selection, or nothing when none is due. `false` when there is nothing to do.
    fn draw(
        &mut self,
        film: &mut Film,
        selected: &mut Selected,
        upcoming: &Upcoming,
    ) -> Result<bool, PlaybackError> {
        for segment in 0..film.playable.segments().len() {
            let source = film.sources.get(&film.store, selected.track, segment);
            if let Some(SubtitleSource::Unsupported(error)) = source {
                selected.report(film.number, *error, &*self.tell);
            }
        }
        if selected.failed {
            return Ok(false);
        }
        let waiting = &upcoming.waiting[..upcoming.len];
        let Some(first) = upcoming.shown.or_else(|| waiting.first().copied()) else {
            return Ok(false);
        };
        let Some(geometry) = film.store.video_at(first) else {
            return Ok(false);
        };
        let screen = &mut self.screen;
        screen.redraw |= upcoming.epoch != screen.epoch || screen.geometry != Some(geometry);
        screen.epoch = upcoming.epoch;
        screen.geometry = Some(geometry);
        // Parts can differ in the kind of their track.
        let part = film.playable.locate(first).segment;
        let source = film.sources.get(&film.store, selected.track, part);
        let gives = match source {
            Some(SubtitleSource::Bitmap(_)) => Gives::Bitmaps,
            _ => Gives::Lines,
        };
        screen.redraw |= gives != screen.gives;
        screen.gives = gives;
        if gives == Gives::Bitmaps {
            return self.draw_bitmap(film, selected, upcoming, first);
        }
        // Feeding needs a renderer, not one of a size. One that is there is configured for the picture to draw only:
        // parts can differ in video, and going back and forth between two would publish the same content every time.
        // One is made only along with a redraw (a new selection, or another output after a failure).
        if film.renderer.is_none() {
            Renderer::ready(&mut film.renderer, &film.store, geometry, self.output)?;
        }
        let Some(renderer) = &mut film.renderer else {
            return Ok(false);
        };
        let fed = match text::sidecar_path(&film.playable, selected.track) {
            Some(path) => {
                let rate = geometry.frame_rate;
                let loaded = self.load_sidecar(film.number, path, rate, renderer, selected);
                // A sidecar is loaded whole, so no line of it arrives later.
                loaded.map(|loaded| loaded.then_some(None))
            }
            None => self
                .feed(&film.store, &mut film.sources, renderer, selected)
                .map(Some),
        };
        let Some(earliest) = fed? else {
            return Ok(false);
        };
        let late = earliest
            .zip(self.screen.last)
            .is_some_and(|(start, last)| start <= self.cue(last));
        self.screen.redraw |= late;
        self.redraw_if_ahead(waiting);
        let Some(target) = self.next_picture(upcoming.shown, waiting) else {
            return Ok(false);
        };
        // A later part can have another video.
        let geometry = film.store.video_at(target).unwrap_or(geometry);
        Renderer::ready(&mut film.renderer, &film.store, geometry, self.output).and_then(|ready| {
            ready.map_or(Ok(false), |(renderer, changed)| {
                self.screen.forced |= changed;
                self.render(renderer, geometry.colour, target, upcoming.epoch)
            })
        })
    }

    /// Draws all pictures again when the last one drawn had a wrong time: pictures come in the order of their times, so
    /// it lies after the newest.
    fn redraw_if_ahead(&mut self, waiting: &[MediaTime]) {
        let ahead = waiting
            .last()
            .zip(self.screen.last)
            .is_some_and(|(&newest, last)| newest < last);
        self.screen.redraw |= ahead;
    }

    /// The next picture to draw, when there is room for it. What waits is dropped first, when it is wrong.
    fn next_picture(
        &mut self,
        shown: Option<MediaTime>,
        waiting: &[MediaTime],
    ) -> Option<MediaTime> {
        if mem::take(&mut self.screen.redraw) {
            self.canvases.reset();
            self.screen.last = None;
            self.screen.forced = true;
        }
        next_time(shown, waiting, self.screen.last).filter(|_| self.canvases.has_room())
    }

    /// As [`Self::draw`], for a part whose track gives bitmaps. `first` is the picture on the screen, or else the next.
    fn draw_bitmap(
        &mut self,
        film: &mut Film,
        selected: &mut Selected,
        upcoming: &Upcoming,
        first: MediaTime,
    ) -> Result<bool, PlaybackError> {
        let waiting = &upcoming.waiting[..upcoming.len];
        // Before the last picture drawn is taken for one to judge late cues by.
        self.redraw_if_ahead(waiting);
        let last = self.screen.last.filter(|_| !self.screen.redraw);
        // The first picture that can still be drawn, and not the next one: a redraw then finds its cue still decoded.
        let at = next_time(upcoming.shown, waiting, None).unwrap_or(first);
        let supply = Supply {
            track: selected.track,
            store: &film.store,
            sources: &mut film.sources,
            epoch: upcoming.epoch,
            at: self.cue(at),
            // The last one that waits: a wrong time further up the queue does not count.
            latest: self.cue(waiting.last().copied().unwrap_or(first)),
            drawn: last.map(|last| self.cue(last)),
        };
        let changed = selected.bitmaps.supply(supply).map_err(playback_error);
        changed.and_then(|changed| {
            self.screen.redraw |= changed;
            self.show_cue(film, &selected.bitmaps, upcoming)
        })
    }

    /// Publishes the bitmap cue of the next picture to draw, when it is another than the last one.
    fn show_cue(
        &mut self,
        film: &Film,
        bitmaps: &Bitmaps,
        upcoming: &Upcoming,
    ) -> Result<bool, PlaybackError> {
        let waiting = &upcoming.waiting[..upcoming.len];
        let Some(target) = self.next_picture(upcoming.shown, waiting) else {
            return Ok(false);
        };
        // A later part can have another video.
        let geometry = film.store.video_at(target);
        let shape = geometry.and_then(|geometry| layout::layout(&geometry, self.output));
        let Some((config, video)) = shape else {
            return Ok(false);
        };
        let cue = bitmaps.timeline.active(self.cue(target));
        let start = cue.map(|cue| cue.start);
        if self.screen.forced || start != self.screen.cue {
            let canvas = cue.map(|cue| {
                self.canvas(config.width, config.height).map(|mut canvas| {
                    canvas.compose_bitmaps(&cue.images, cue.source, video);
                    canvas
                })
            });
            self.publish(upcoming.epoch, target, canvas.transpose()?);
            self.screen.cue = start;
        }
        self.screen.last = Some(target);
        Ok(true)
    }

    /// Loads the sidecar at `path` into the session, unless it is there. One that cannot be loaded is told, and leaves
    /// the track without lines. `false` when the read was interrupted, so that the next step reads again.
    fn load_sidecar(
        &mut self,
        number: u32,
        path: &VPath,
        frame_rate: Option<f64>,
        renderer: &mut Renderer,
        selected: &mut Selected,
    ) -> Result<bool, PlaybackError> {
        if selected.fed.is_some() {
            return Ok(true);
        }
        let script =
            text::sidecar_script(path, &self.opener, &self.interrupt, self.style, frame_rate);
        let Some(script) = script.transpose() else {
            return Ok(false);
        };
        let session = &mut renderer.session;
        session.reset_track().map_err(failed).map(|()| {
            let loaded =
                script.and_then(|script| session.load_script(&script).map_err(text::invalid));
            if let Err(error) = loaded {
                selected.report(number, error, &*self.tell);
            }
            selected.fed = Some(Fed::default());
            true
        })
    }

    /// Feeds the track what has arrived, after loading it when it has to be. Returns where the earliest new line starts.
    fn feed(
        &mut self,
        store: &SubtitleStore,
        sources: &mut Sources,
        renderer: &mut Renderer,
        selected: &mut Selected,
    ) -> Result<Option<MediaTime>, PlaybackError> {
        let (track, style) = (selected.track, self.style);
        settle(&mut selected.fed, &mut self.screen.redraw, |fed| {
            let session = &mut renderer.session;
            let feeding = Feeding {
                track,
                store,
                sources,
                session,
                style,
            };
            load(fed, feeding)
        })
    }

    /// Renders the picture at `target` and publishes it when it differs, or has to be seen.
    fn render(
        &mut self,
        renderer: &mut Renderer,
        colour: VideoColour,
        target: MediaTime,
        epoch: u32,
    ) -> Result<bool, PlaybackError> {
        let canvas = self.canvas(renderer.config.width, renderer.config.height);
        let time = self.cue(target).as_millis();
        canvas.map(|mut canvas| {
            let frame = renderer.session.render(time);
            if !self.screen.forced && frame.change() == Change::None {
                self.screen.held = Some(canvas);
            } else {
                let mut images = frame.images().peekable();
                let canvas = if images.peek().is_some() {
                    canvas.compose(images, frame.matrix(), colour);
                    Some(canvas)
                } else {
                    self.screen.held = Some(canvas);
                    None
                };
                self.publish(epoch, target, canvas);
            }
            self.screen.last = Some(target);
            true
        })
    }

    /// An empty canvas or one to draw over, of this size.
    fn canvas(&mut self, width: u32, height: u32) -> Result<SubtitleCanvas, PlaybackError> {
        let fits = |canvas: &SubtitleCanvas| (canvas.width(), canvas.height()) == (width, height);
        // A canvas of another size is dropped.
        let spare = self
            .screen
            .held
            .take()
            .filter(fits)
            .or_else(|| iter::from_fn(|| self.canvases.spare()).find(fits));
        spare.map_or_else(|| SubtitleCanvas::new(width, height).map_err(failed), Ok)
    }

    /// Copies the canvas into an upload buffer, so that the thread that shows it does not have to. `None` without a
    /// device, for a canvas without content, and when no buffer is free: that thread then uploads the canvas itself.
    fn stage(&mut self, canvas: &SubtitleCanvas) -> Option<SubtitleSlot> {
        let device = self.staging_device.as_ref()?;
        let size = (canvas.width(), canvas.height());
        self.ring.take_if(|(made_for, _)| *made_for != size);
        let new = || (size, SubtitleStaging::new(device.clone()));
        let (_, staging) = self.ring.get_or_insert_with(new);
        staging.write(&subtitle_image(canvas)).ok()
    }

    /// Says what shows from the picture at `target` on.
    fn publish(&mut self, epoch: u32, target: MediaTime, canvas: Option<SubtitleCanvas>) {
        self.screen.drawn |= canvas.is_some();
        let staged = canvas.as_ref().and_then(|canvas| self.stage(canvas));
        self.canvases.push(CanvasChange {
            epoch,
            from: target,
            canvas,
            staged,
        });
        // A paused player draws again only when it is told.
        let shown = self.frames.upcoming().shown;
        if mem::take(&mut self.screen.forced) || shown.is_some_and(|shown| target <= shown) {
            (self.tell)(SubtitleNote::Changed);
        }
    }

    /// Gives the selection up, because it cannot be drawn.
    fn fail(&mut self, film: &mut Film, selected: &mut Selected, error: PlaybackError) {
        selected.failed = true;
        selected.fed = None;
        film.renderer = None;
        self.screen.held = None;
        selected.report(film.number, error, &*self.tell);
        if self.screen.drawn {
            self.publish_blank();
        }
    }
}

/// Feeds a track with `supply`, which loads one that is not loaded, and returns where the earliest new line starts. A
/// line that was fed and is wrong now cannot be taken back, so the track is loaded again, once in a step: a line that
/// is found wrong then leaves it to be loaded in the next one. A loaded track is drawn anew.
pub(crate) fn settle<E>(
    fed: &mut Option<Fed>,
    redraw: &mut bool,
    mut supply: impl FnMut(&mut Option<Fed>) -> Result<Arrived, E>,
) -> Result<Option<MediaTime>, E> {
    let mut once = |fed: &mut Option<Fed>| {
        *redraw |= fed.is_none();
        let arrived = supply(fed);
        if arrived.as_ref().is_ok_and(|arrived| arrived.stale) {
            *fed = None;
        }
        arrived
    };
    let arrived = once(fed).and_then(|arrived| {
        if arrived.stale {
            once(fed)
        } else {
            Ok(arrived)
        }
    });
    arrived.map(|arrived| arrived.earliest)
}

/// Loads the track into the session when `fed` is `None`, and feeds it what has arrived.
fn load(fed: &mut Option<Fed>, feeding: Feeding<'_>) -> Result<Arrived, PlaybackError> {
    let loaded = match fed {
        Some(fed) => Ok(fed),
        empty => feeding
            .session
            .reset_track()
            .map_err(failed)
            .and_then(|()| {
                let flushed = feeding.sources.flush(feeding.track);
                flushed.map_err(playback_error)
            })
            .map(|()| empty.insert(Fed::default())),
    };
    loaded.and_then(|fed| fed.feed(feeding).map_err(failed))
}

/// What the viewer gets to know when `libass` or a canvas fails.
fn failed(_: FfiError) -> PlaybackError {
    PlaybackError::Failed
}

/// The first of the pictures, the one on the screen and then those that wait, that is after `last` and not after any
/// that follows it. A time that a later picture precedes is wrong.
pub(crate) fn next_time(
    shown: Option<MediaTime>,
    waiting: &[MediaTime],
    last: Option<MediaTime>,
) -> Option<MediaTime> {
    let shown = shown.into_iter().map(|time| (time, waiting));
    let rest = waiting.iter().enumerate();
    // A time is not after itself, so it can be among those that follow.
    let rest = rest.map(|(n, &time)| (time, &waiting[n..]));
    let mut times = shown.chain(rest);
    let due = times.find(|(time, later)| {
        last.is_none_or(|last| *time > last) && later.iter().all(|later| time <= later)
    });
    due.map(|(time, _)| time)
}

impl Selected {
    fn new(track: TrackId) -> Self {
        Self {
            track,
            fed: None,
            told: false,
            failed: false,
            bitmaps: Bitmaps::default(),
        }
    }

    /// Tells an error, the first one of the selection only.
    fn report(&mut self, number: u32, error: PlaybackError, tell: &dyn Fn(SubtitleNote)) {
        if !mem::replace(&mut self.told, true) {
            let track = self.track;
            tell(SubtitleNote::Failed {
                number,
                track,
                error,
            });
        }
    }
}

impl Renderer {
    /// The renderer in `slot`, made or configured anew where the video or the output has changed, and whether it was.
    /// `None` when there is nothing to draw on.
    fn ready<'a>(
        slot: &'a mut Option<Renderer>,
        store: &SubtitleStore,
        geometry: VideoGeometry,
        output: Option<(u32, u32)>,
    ) -> Result<Option<(&'a mut Renderer, bool)>, PlaybackError> {
        let Some((config, _)) = layout::layout(&geometry, output) else {
            return Ok(None);
        };
        let made_for = (geometry, output);
        let (renderer, changed) = match slot.take() {
            Some(renderer) if renderer.made_for == made_for => (renderer, false),
            old => {
                let session = match old {
                    Some(mut old) => old.session.configure(config).map(|()| old.session),
                    None => Session::new(config, None).map(|mut session| {
                        for font in store.fonts() {
                            // One that `libass` refuses is left out.
                            let _ = session.add_font(&font.name, &font.data);
                        }
                        session
                    }),
                };
                let renderer = session.map_err(failed).map(|session| Renderer {
                    session,
                    config,
                    made_for,
                })?;
                (renderer, true)
            }
        };
        Ok(Some((slot.insert(renderer), changed)))
    }
}

impl Worker for SubtitleWorker {
    type Command = SubtitleCommand;

    fn command(&mut self, command: SubtitleCommand) {
        match command {
            SubtitleCommand::Film {
                number,
                playable,
                store,
            } => {
                self.film = Some(Film {
                    number,
                    playable,
                    store,
                    sources: Sources::default(),
                    renderer: None,
                });
                self.selected = None;
                self.screen.held = None;
            }
            SubtitleCommand::Select(Some(track)) => {
                self.selected = Some(Selected::new(track));
                self.screen.redraw = true;
            }
            SubtitleCommand::Select(None) => {
                self.selected = None;
                self.publish_blank();
            }
            SubtitleCommand::Delay(delay) => {
                self.delay = delay;
                self.screen.redraw = true;
            }
            SubtitleCommand::Style(style) => {
                self.style = style;
                self.screen.redraw = true;
                // ASS has its own styles, and its lines stay.
                if let (Some(film), Some(selected)) = (&self.film, &mut self.selected)
                    && (film.sources.has_text(selected.track)
                        || text::is_styled_sidecar(&film.playable, selected.track))
                {
                    selected.fed = None;
                }
            }
            SubtitleCommand::Output(output) => {
                self.output = Some(output);
                self.screen.redraw = true;
                if let Some(selected) = &mut self.selected {
                    selected.failed = false;
                }
            }
            SubtitleCommand::Close => {
                self.film = None;
                self.selected = None;
                self.publish_blank();
            }
        }
    }

    fn step(&mut self) -> Step {
        let upcoming = self.frames.upcoming();
        let first = upcoming.waiting[..upcoming.len].first().copied();
        if let Some(first) = first {
            self.canvases.collapse(upcoming.epoch, first);
        }
        if let Some(film) = &self.film {
            let track = self.selected.as_ref().map(|selected| selected.track);
            let at = first.map(|first| (upcoming.epoch, self.cue(first)));
            film.store.watch(track, at);
        }
        let Some(mut selected) = self.selected.take() else {
            // Also a canvas that has just come back.
            self.screen.held = None;
            self.canvases.free();
            self.ring = None;
            return Step::Wait(REST);
        };
        let mut busy = false;
        if let Some(mut film) = self.film.take() {
            busy = self
                .draw(&mut film, &mut selected, &upcoming)
                .unwrap_or_else(|error| {
                    self.fail(&mut film, &mut selected, error);
                    false
                });
            self.film = Some(film);
        }
        self.selected = Some(selected);
        if busy { Step::Busy } else { Step::Wait(REST) }
    }
}
