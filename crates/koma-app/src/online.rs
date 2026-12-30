//! Whether requests to online services may go out (D22 of the plan of step 11, pull request 7).
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};

use koma_net::OfflineFlag;

/// Whether requests may go out. Offline until the settings were read, and until the first start notice was closed.
///
/// Each method is one atomic operation: it takes no lock, waits for nothing, cannot panic and calls nobody. The inbox of
/// `koma-store` calls some of them under its lock and relies on that, so this type never gets a callback.
pub struct Online {
    offline: OfflineFlag,
    notice: AtomicBool,
}

impl Online {
    /// Offline, with the notice still open.
    #[must_use]
    pub fn new() -> Self {
        Self {
            offline: OfflineFlag::new(true),
            notice: AtomicBool::new(false),
        }
    }

    /// Offline mode is turned on: nothing more goes out, before it is saved.
    pub fn go_offline(&self) {
        self.offline.set_offline(true);
    }

    /// What the settings hold. Call it only when no newer wish of the user waits to be saved.
    pub fn stored(&self, offline: bool) {
        self.offline.set_offline(offline);
    }

    /// The first start notice was closed.
    pub fn notice_closed(&self) {
        self.notice.store(true, Ordering::Release);
    }

    /// Whether the first start notice was closed.
    #[must_use]
    pub fn notice_seen(&self) -> bool {
        self.notice.load(Ordering::Acquire)
    }

    /// Whether a request may go out now: the notice was closed and Koma is not offline.
    #[must_use]
    pub fn may_ask(&self) -> bool {
        self.notice_seen() && !self.offline.is_offline()
    }

    /// A clone of the offline switch, so that `NetClient` shares the one switch of the program.
    #[must_use]
    pub fn flag(&self) -> OfflineFlag {
        self.offline.clone()
    }
}

impl Default for Online {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
