//! The artwork service: two threads that load the pictures the pages want, and the hand-over to the frame (step 11
//! design, sections 4.1 to 4.4; ADR-0031, ADR-0066).
#![forbid(unsafe_code)]

use std::time::SystemTime;

use koma_artwork::{DecodedImage, Wanted, decode_full};
use koma_core::Interrupt;
use koma_net::DiskCache;

/// How the load of a picture ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Loaded<S> {
    /// The picture is in upload memory.
    Ready {
        /// The picture.
        staged: S,
        /// The bytes of its texture.
        bytes: u64,
    },
    /// No usable file: the item's enrichment has to bring it.
    Missing,
    /// It could not be put into upload memory, the load was interrupted, or it panicked.
    Failed,
}

/// Reads the picture from the store, decodes it, crops and scales it to its size and hands it to `stage`, which puts it
/// into upload memory. A file that is not there, has expired or cannot be decoded is [`Loaded::Missing`]. Blocking:
/// call it on a worker.
pub fn load_picture<S>(
    store: &DiskCache,
    wanted: &Wanted,
    now: SystemTime,
    interrupt: &Interrupt,
    stage: impl FnOnce(&DecodedImage) -> Option<S>,
) -> Loaded<S> {
    load_until(store, wanted, now, &|| interrupt.is_triggered(), stage)
}

/// [`load_picture`], with the interrupt as a question, so that a test can answer it between two steps.
fn load_until<S>(
    store: &DiskCache,
    wanted: &Wanted,
    now: SystemTime,
    stopped: &dyn Fn() -> bool,
    stage: impl FnOnce(&DecodedImage) -> Option<S>,
) -> Loaded<S> {
    if stopped() {
        return Loaded::Failed;
    }
    let Some(entry) = store.get_named(wanted.id.key(), now) else {
        return Loaded::Missing;
    };
    if stopped() {
        return Loaded::Failed;
    }
    let Ok(full) = decode_full(&entry.body) else {
        return Loaded::Missing;
    };
    drop(entry);
    // Decoding takes most of the time: the largest accepted picture alone takes longer than shutdown waits.
    if stopped() {
        return Loaded::Failed;
    }
    let picture = full.fit_to(wanted.id.size());
    if stopped() {
        return Loaded::Failed;
    }
    stage(&picture).map_or(Loaded::Failed, |staged| Loaded::Ready {
        staged,
        bytes: picture.rgba.len() as u64,
    })
}

#[cfg(test)]
mod tests;
