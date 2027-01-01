//! Logic-free Wayland `wp_presentation` FFI shim (ADR-0019, V-26).
//!
//! Like the activation shim it wraps winit's `wl_display`, owns its own event queue and never reads or dispatches
//! winit's: winit reads the socket and libwayland sorts the events into this queue.

use std::any::Any;
use std::sync::Arc;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::wp::presentation_time::client::wp_presentation::{self, WpPresentation};
use wayland_protocols::wp::presentation_time::client::wp_presentation_feedback::{
    self, WpPresentationFeedback,
};

use super::{Presented, shown};

#[derive(Default)]
struct State {
    answers: Vec<Presented>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut State,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qhandle: &QueueHandle<State>,
    ) {
    }
}

impl Dispatch<WpPresentation, ()> for State {
    fn event(
        _state: &mut State,
        _proxy: &WpPresentation,
        _event: wp_presentation::Event,
        _data: &(),
        _conn: &Connection,
        _qhandle: &QueueHandle<State>,
    ) {
    }
}

/// The data of each feedback object is the number of its frame.
impl Dispatch<WpPresentationFeedback, u64> for State {
    fn event(
        state: &mut State,
        _proxy: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        frame: &u64,
        _conn: &Connection,
        _qhandle: &QueueHandle<State>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                ..
            } => state
                .answers
                .push(shown(*frame, tv_sec_hi, tv_sec_lo, tv_nsec, refresh)),
            wp_presentation_feedback::Event::Discarded => {
                state.answers.push(Presented::Discarded { frame: *frame });
            }
            _ => {}
        }
    }
}

/// Asks the compositor when each frame of one window was shown.
pub struct Presentations {
    state: State,
    queue: EventQueue<State>,
    presentation: WpPresentation,
    surface: wl_surface::WlSurface,
    conn: Connection,
    // Last, so that it is dropped after everything that uses its display and surface.
    _window: Arc<dyn Any>,
}

impl Presentations {
    /// `None` without Wayland or without `wp_presentation`. Keeps the window alive, so its handles stay valid. Waits
    /// for one round trip to the compositor.
    #[must_use]
    pub fn new<W: HasDisplayHandle + HasWindowHandle + 'static>(window: Arc<W>) -> Option<Self> {
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(handle)) = (
            window.display_handle().ok()?.as_raw(),
            window.window_handle().ok()?.as_raw(),
        ) else {
            return None;
        };
        // SAFETY: `display` is a live `wl_display`. `raw-window-handle` 0.6.2 says of the handles of an object that
        // they "should last for the lifetime of the object", and `window` becomes the last field of the returned
        // value, so the connection and the surface made here are dropped before the window goes; winit's window also
        // keeps its connection (`WindowState::connection`, winit 0.30.13). The backend neither takes ownership of the
        // display nor closes it.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let conn = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&conn).ok()?;
        let presentation = globals
            .bind::<WpPresentation, _, _>(&queue.handle(), 1..=1, ())
            .ok()?;
        // SAFETY: `handle.surface` is the `wl_surface` of `window`, which lives as long as `window` by the same
        // contract, and belongs to the display above.
        let surface_id = unsafe {
            ObjectId::from_ptr(
                wl_surface::WlSurface::interface(),
                handle.surface.as_ptr().cast(),
            )
        }
        .ok()?;
        let surface = wl_surface::WlSurface::from_id(&conn, surface_id).ok()?;
        Some(Self {
            state: State::default(),
            queue,
            presentation,
            surface,
            conn,
            _window: window,
        })
    }

    /// Asks about the next commit of the window: call it before the frame is presented. `frame` comes back with the
    /// answer.
    pub fn request(&self, frame: u64) {
        let _ = self
            .presentation
            .feedback(&self.surface, &self.queue.handle(), frame);
        // A request that cannot be sent gives no answer, which the reader of the sample sees.
        let _ = self.conn.flush();
    }

    /// What has arrived since the last call. Never waits.
    pub fn take(&mut self) -> Vec<Presented> {
        let _ = self.queue.dispatch_pending(&mut self.state);
        std::mem::take(&mut self.state.answers)
    }
}
