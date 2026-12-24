//! Koma's artwork pipeline: recognised local filenames, bounded decode/resize, `BlurHash`, room wash colours,
//! 256 MiB VRAM LRU tracking, and cached HTTPS retrieval (ADR-0026, ADR-0028, ADR-0029).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod blurhash;
pub mod budget;
pub mod colour;
pub mod decode;
pub mod fetch;
pub mod local;

pub use blurhash::{DEFAULT_COMPONENTS_X, DEFAULT_COMPONENTS_Y, decode_blurhash, encode_blurhash};
pub use budget::{DEFAULT_VRAM_BUDGET_BYTES, TextureBudget};
pub use colour::{HOUSE_RGB, MAX_WASH_LUMINANCE, extract_wash_rgb, mix_room_rgb, wcag_contrast};
pub use decode::{
    DecodedImage, MAX_DECODED_BYTES, MAX_IMAGE_DIM, SizeBucket, decode_and_resize, target_pixels,
};
pub use fetch::{ARTWORK_CACHE_TTL, ArtworkAsset, ArtworkPipeline};
pub use local::{LocalArtworkRole, classify_local_artwork, find_local_artwork};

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
    /// Remote URL failed HTTPS safety checks (ADR-0029).
    #[error("unsafe artwork url")]
    InvalidUrl,
    /// A network error occurred while fetching artwork.
    #[error("{0}")]
    Network(#[from] koma_net::NetError),
    /// A remote artwork server returned an unexpected HTTP status code.
    #[error("artwork server returned http {0}")]
    HttpStatus(u16),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display_and_conversion_are_safe() {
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
        assert_eq!(ArtworkError::InvalidUrl.to_string(), "unsafe artwork url");
        assert_eq!(
            ArtworkError::HttpStatus(404).to_string(),
            "artwork server returned http 404"
        );
        let net = ArtworkError::from(koma_net::NetError::Offline);
        assert_eq!(net.to_string(), "offline mode is enabled");
    }
}
