//! What a program that measures the window is told by it: the `perf` example, which includes the window's code. Koma
//! itself passes no observer. Types only.

use koma_render::wgpu;
use koma_ui::bind::Bridge;
use koma_ui::ui::AppWindow;

use crate::notifier::RenderPhase;

/// A hook of the renderer.
pub type PhaseHook = Box<dyn FnMut(RenderPhase)>;

/// Told of each change of the textures.
pub type TextureHook = Box<dyn FnMut(TextureChange)>;

/// Called with the wired window, what drives its pages and the device that draws it.
pub type ReadyHook = Box<dyn FnOnce(&AppWindow, &Bridge, &wgpu::Device)>;

/// What a measuring program is told by the window.
pub struct Observer {
    /// Each phase of the renderer, before the picture hook. At teardown the hooks are called in reverse, so there
    /// `after` comes before `before`.
    pub before: PhaseHook,
    /// The same phase, after the picture hook.
    pub after: PhaseHook,
    /// A texture was handed to Slint, or let go of.
    pub textures: TextureHook,
    /// The window is wired; called once, just before the event loop.
    pub ready: ReadyHook,
}

/// A change of the textures that hold pictures, with their width in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureChange {
    /// A texture was handed to Slint.
    Shown {
        /// Its width.
        width: u32,
    },
    /// A texture was let go of.
    Retired {
        /// Its width.
        width: u32,
    },
}
