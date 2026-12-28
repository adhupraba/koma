//! Coordinator for the single rendering notifier on Slint's window (step 11 design §3, §4.5, §4.6).
//!
//! Slint allows one rendering notifier per window. First-frame signalling, teardown, artwork
//! copies, and video drawing register here instead of replacing one another.
#![forbid(unsafe_code)]

/// Abstract rendering phase corresponding to `slint::RenderingState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderPhase {
    /// Graphics context is ready before the first frame.
    Setup,
    /// Called immediately before Slint renders a frame.
    BeforeRendering,
    /// Called immediately after Slint finishes rendering a frame.
    AfterRendering,
    /// Called once when Slint tears down its graphics context.
    Teardown,
}

/// One-shot lifecycle actions reported by [`Notifier::on_phase`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderActions {
    /// `true` once, on the very first `AfterRendering` event (starts the splash and post-first-frame work).
    pub first_frame: bool,
    /// `true` once, on the first `Teardown` event (runs shutdown stage `Pictures`).
    pub teardown: bool,
}

type Hook = Box<dyn FnMut(RenderPhase)>;

/// Dispatches rendering phases to registered hooks and emits one-shot first-frame and teardown flags.
#[derive(Default)]
pub struct Notifier {
    hooks: Vec<Hook>,
    first_frame_done: bool,
    teardown_done: bool,
}

impl Notifier {
    /// Creates an empty notifier with no hooks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a hook invoked on every rendering phase.
    ///
    /// Hooks run in registration order on `Setup`, `BeforeRendering`, and `AfterRendering`, and in
    /// reverse order on `Teardown` so later subscribers release resources before earlier ones.
    pub fn register(&mut self, hook: impl FnMut(RenderPhase) + 'static) {
        self.hooks.push(Box::new(hook));
    }

    /// Handles a rendering phase, notifies registered hooks, and returns any one-shot lifecycle actions.
    pub fn on_phase(&mut self, phase: RenderPhase) -> RenderActions {
        let mut actions = RenderActions::default();
        match phase {
            RenderPhase::Teardown => {
                if !self.teardown_done {
                    self.teardown_done = true;
                    actions.teardown = true;
                    for hook in self.hooks.iter_mut().rev() {
                        hook(phase);
                    }
                }
            }
            RenderPhase::AfterRendering => {
                for hook in &mut self.hooks {
                    hook(phase);
                }
                if !self.first_frame_done {
                    self.first_frame_done = true;
                    actions.first_frame = true;
                }
            }
            RenderPhase::Setup | RenderPhase::BeforeRendering => {
                for hook in &mut self.hooks {
                    hook(phase);
                }
            }
        }
        actions
    }

    /// Marks the first frame as done when Slint declines to install a rendering notifier, so the
    /// splash does not wait forever. Returns `true` only the first time.
    pub fn fallback_first_frame(&mut self) -> bool {
        if self.first_frame_done {
            return false;
        }
        self.first_frame_done = true;
        true
    }

    /// Whether the first frame has already been reported.
    #[must_use]
    pub fn has_drawn_first_frame(&self) -> bool {
        self.first_frame_done
    }

    /// Whether teardown has already been reported.
    #[must_use]
    pub fn has_torn_down(&self) -> bool {
        self.teardown_done
    }
}

#[cfg(test)]
mod tests;
