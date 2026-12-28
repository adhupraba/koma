//! Logic-free Wayland `xdg_activation_v1` FFI shim (ADR-0019).
//!
//! Uses `wayland-client`'s foreign display wrapper so it owns its own event queue and never closes
//! or dispatches winit's `wl_display`.

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

struct State;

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

impl Dispatch<XdgActivationV1, ()> for State {
    fn event(
        _state: &mut State,
        _proxy: &XdgActivationV1,
        _event: <XdgActivationV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qhandle: &QueueHandle<State>,
    ) {
    }
}

/// Maximum accepted length of a Wayland/X11 activation token in bytes (ADR-0026).
const MAX_ACTIVATION_TOKEN_BYTES: usize = 1024;

/// Activates an existing Wayland window surface with an `xdg_activation_v1` token (Linux Wayland only).
///
/// Returns `true` when the activation request was sent and flushed, or `false` on non-Wayland handles,
/// invalid/empty/overlong tokens, missing protocol support, or compositor errors.
///
/// # Safety
/// When `display` and `window` are Wayland handles, `display.display` must be a live `wl_display`
/// pointer and `window.surface` must be a live `wl_surface` belonging to `display` for the
/// duration of this call.
#[must_use]
pub unsafe fn activate_wayland_surface(
    display: RawDisplayHandle,
    window: RawWindowHandle,
    token: &str,
) -> bool {
    let token = token.trim();
    if token.is_empty()
        || token.len() > MAX_ACTIVATION_TOKEN_BYTES
        || token.chars().any(char::is_control)
    {
        return false;
    }
    let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(window)) = (display, window)
    else {
        return false;
    };
    // SAFETY: Caller passes live Wayland `wl_display` and `wl_surface` pointers owned by winit
    // for the duration of the `with_winit_window` callback; `from_foreign_display` does not take
    // ownership or close the display on drop.
    let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
    let conn = Connection::from_backend(backend);
    let Ok((globals, queue)) = registry_queue_init::<State>(&conn) else {
        return false;
    };
    let Ok(activation) = globals.bind::<XdgActivationV1, _, _>(&queue.handle(), 1..=1, ()) else {
        return false;
    };
    // SAFETY: `window.surface` is a live `wl_surface` proxy belonging to `display`.
    let Ok(surface_id) = (unsafe {
        ObjectId::from_ptr(
            wl_surface::WlSurface::interface(),
            window.surface.as_ptr().cast(),
        )
    }) else {
        return false;
    };
    let Ok(surface) = wl_surface::WlSurface::from_id(&conn, surface_id) else {
        return false;
    };
    activation.activate(token.to_owned(), &surface);
    activation.destroy();
    conn.flush().is_ok()
}
