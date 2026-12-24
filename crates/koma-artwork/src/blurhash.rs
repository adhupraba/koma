//! `BlurHash` placeholder encoding and bounded decoding.

use crate::ArtworkError;
use crate::decode::{DecodedImage, check_dimensions};

/// Default horizontal `BlurHash` component count.
pub const DEFAULT_COMPONENTS_X: u32 = 4;

/// Default vertical `BlurHash` component count.
pub const DEFAULT_COMPONENTS_Y: u32 = 3;

/// Encodes `image` into a compact `BlurHash` string using [`DEFAULT_COMPONENTS_X`] by [`DEFAULT_COMPONENTS_Y`].
///
/// # Errors
/// Returns [`ArtworkError::InvalidBlurHash`] if encoding fails.
pub fn encode_blurhash(image: &DecodedImage) -> Result<String, ArtworkError> {
    check_dimensions(image.width, image.height)?;
    let expected = usize::try_from(image.width)
        .ok()
        .and_then(|w| {
            usize::try_from(image.height)
                .ok()
                .and_then(|h| w.checked_mul(h))
        })
        .and_then(|px| px.checked_mul(4));
    if expected != Some(image.rgba.len()) {
        return Err(ArtworkError::InvalidBlurHash);
    }
    blurhash::encode(
        DEFAULT_COMPONENTS_X,
        DEFAULT_COMPONENTS_Y,
        image.width,
        image.height,
        &image.rgba,
    )
    .map_err(|_| ArtworkError::InvalidBlurHash)
}

/// Decodes a `BlurHash` string into an RGBA8 image of `width` × `height`.
///
/// # Errors
/// Returns [`ArtworkError::Limit`] if `width`/`height` exceed ADR-0026 limits, or
/// [`ArtworkError::InvalidBlurHash`] if `hash` is malformed.
pub fn decode_blurhash(hash: &str, width: u32, height: u32) -> Result<DecodedImage, ArtworkError> {
    check_dimensions(width, height)?;
    let rgba =
        blurhash::decode(hash, width, height, 1.0).map_err(|_| ArtworkError::InvalidBlurHash)?;
    Ok(DecodedImage {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_blurhash_and_checks_limits() {
        let img = DecodedImage {
            width: 8,
            height: 8,
            rgba: [64, 128, 192, 255].repeat(64),
        };
        let hash = encode_blurhash(&img).unwrap();
        assert!(!hash.is_empty());

        let decoded = decode_blurhash(&hash, 16, 16).unwrap();
        assert_eq!((decoded.width, decoded.height), (16, 16));
        assert_eq!(decoded.rgba.len(), 16 * 16 * 4);

        let bad = DecodedImage {
            width: 8,
            height: 8,
            rgba: vec![0; 4],
        };
        assert_eq!(encode_blurhash(&bad), Err(ArtworkError::InvalidBlurHash));
        assert_eq!(
            encode_blurhash(&DecodedImage {
                width: 0,
                height: 1,
                rgba: Vec::new(),
            }),
            Err(ArtworkError::Limit)
        );
        assert_eq!(
            encode_blurhash(&DecodedImage {
                width: 1,
                height: 0,
                rgba: Vec::new(),
            }),
            Err(ArtworkError::Limit)
        );
        assert_eq!(
            encode_blurhash(&DecodedImage {
                width: crate::decode::MAX_IMAGE_DIM + 1,
                height: 1,
                rgba: Vec::new(),
            }),
            Err(ArtworkError::Limit)
        );
        assert_eq!(
            decode_blurhash("bad", 16, 16),
            Err(ArtworkError::InvalidBlurHash)
        );
        assert_eq!(decode_blurhash(&hash, 0, 16), Err(ArtworkError::Limit));
    }
}
