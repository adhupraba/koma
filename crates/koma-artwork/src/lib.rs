//! Koma's artwork pipeline: recognised local filenames, bounded decode, crop and scale, `BlurHash`, room wash colours,
//! the queue of the pictures that pages ask for, the cache of those on the GPU, and the store that fetches, checks and
//! keeps pictures (ADR-0026, ADR-0028, ADR-0029, ADR-0071).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod blurhash;
pub mod cache;
pub mod colour;
pub mod decode;
pub mod local;
pub mod queue;
pub mod store;

pub use blurhash::{DEFAULT_COMPONENTS_X, DEFAULT_COMPONENTS_Y, decode_blurhash, encode_blurhash};
pub use cache::{Added, PictureCache, PictureId, TEXTURE_BYTES};
pub use colour::{HOUSE_RGB, MAX_WASH_LUMINANCE, extract_wash_rgb, mix_room_rgb, wcag_contrast};
pub use decode::{
    DecodedImage, FullPicture, MAX_DECODED_BYTES, MAX_IMAGE_DIM, SizeBucket, decode_full,
    decode_to, decode_whole, target_pixels,
};
pub use local::{LocalArtworkRole, classify_local_artwork, find_local_artwork};
pub use queue::{FRAME_BYTES, FRAME_PICTURES, PictureQueue, READY_BYTES, Wanted};
pub use store::{ArtworkAsset, Pictures, STORE_BYTES, process_bytes};

/// Safe errors produced by `koma-artwork` (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ArtworkError {
    /// Image dimensions or decoded byte size exceeded ADR-0026 limits.
    #[error("artwork exceeds image limits")]
    Limit,
    /// Image format is unsupported or data is invalid/corrupt.
    #[error("invalid or unsupported artwork image")]
    InvalidImage,
    /// `BlurHash` encoding or decoding failed.
    #[error("invalid blurhash")]
    InvalidBlurHash,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_is_safe() {
        assert_eq!(
            ArtworkError::Limit.to_string(),
            "artwork exceeds image limits"
        );
        assert_eq!(
            ArtworkError::InvalidImage.to_string(),
            "invalid or unsupported artwork image"
        );
        assert_eq!(
            ArtworkError::InvalidBlurHash.to_string(),
            "invalid blurhash"
        );
    }
}
