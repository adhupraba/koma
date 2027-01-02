//! Koma's playback engine (ADR-0012, ADR-0031): it opens, plays, pauses and seeks, and names the picture to show.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod audio;
mod clock;
mod core;
mod decode;
mod demux;
mod engine;
mod frames;
mod packets;
mod picture;
mod player;
mod resolve;
mod subtitles;
#[cfg(test)]
mod test_media;
mod video;
mod view;
mod worker;

pub use demux::Opener;
pub use frames::ReleaseTicket;
pub use koma_subs::{Rect, SubtitleCanvas};
pub use picture::{display_time, gpu_frame, source_frame, subtitle_image};
pub use player::{Picture, Player, VideoConfig};
pub use resolve::{Sidecar, playable};
pub use view::{Drawn, VideoView};
