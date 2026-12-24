//! Mean artwork colour extraction, luminance-clamped room wash colours (V-28), and WCAG 2.x contrast helpers.

use crate::decode::DecodedImage;

/// `house` background colour (`#1A0F14`, `docs/design/theme-tokens.md` §1).
pub const HOUSE_RGB: [u8; 3] = [0x1A, 0x0F, 0x14];

/// Maximum relative luminance allowed for extracted artwork wash colours so `room = artwork.mix(house, 0.4)` stays
/// dark enough for light ivory text (`docs/design/theme-tokens.md` §4, V-28).
pub const MAX_WASH_LUMINANCE: f64 = 0.10;

/// Extracts the sRGB mean of pixels with alpha `>= 128`, scaled in linear light to [`MAX_WASH_LUMINANCE`] (`u8`
/// rounding can overshoot by ~0.002), falling back to [`HOUSE_RGB`] when no opaque pixels exist.
#[must_use]
pub fn extract_wash_rgb(image: &DecodedImage) -> [u8; 3] {
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    for px in image.rgba.chunks_exact(4) {
        if px[3] >= 128 {
            sum_r += u64::from(px[0]);
            sum_g += u64::from(px[1]);
            sum_b += u64::from(px[2]);
            count += 1;
        }
    }
    if count == 0 {
        return HOUSE_RGB;
    }
    #[allow(clippy::cast_possible_truncation)]
    // Guarded: each channel sum is at most `count * 255`.
    let avg = [
        (sum_r / count) as u8,
        (sum_g / count) as u8,
        (sum_b / count) as u8,
    ];
    clamp_wash_rgb(avg)
}

/// Mixes `artwork_rgb` (40%) with [`HOUSE_RGB`] (60%) in sRGB, matching `docs/design/theme-tokens.md` §2.
#[must_use]
pub fn mix_room_rgb(artwork_rgb: [u8; 3]) -> [u8; 3] {
    [
        mix_channel(artwork_rgb[0], HOUSE_RGB[0]),
        mix_channel(artwork_rgb[1], HOUSE_RGB[1]),
        mix_channel(artwork_rgb[2], HOUSE_RGB[2]),
    ]
}

/// Computes the WCAG 2.x contrast ratio between two sRGB colours (`1.0..=21.0`).
#[must_use]
pub fn wcag_contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn clamp_wash_rgb(rgb: [u8; 3]) -> [u8; 3] {
    let lum = relative_luminance(rgb);
    if lum <= MAX_WASH_LUMINANCE {
        return rgb;
    }
    // Scale in linear light so relative luminance matches `MAX_WASH_LUMINANCE` while preserving hue.
    let scale = MAX_WASH_LUMINANCE / lum;
    [
        linear_to_srgb(srgb_to_linear(rgb[0]) * scale),
        linear_to_srgb(srgb_to_linear(rgb[1]) * scale),
        linear_to_srgb(srgb_to_linear(rgb[2]) * scale),
    ]
}

fn mix_channel(artwork: u8, house: u8) -> u8 {
    let mixed = 0.4 * f32::from(artwork) + 0.6 * f32::from(house);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded: `mixed` lies in `[0.0, 255.0]`.
    let out = mixed.round() as u8;
    out
}

fn srgb_to_linear(channel: u8) -> f64 {
    let norm = f64::from(channel) / 255.0;
    if norm <= 0.04045 {
        norm / 12.92
    } else {
        ((norm + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(linear: f64) -> u8 {
    let clamped = linear.clamp(0.0, 1.0);
    let srgb = if clamped <= 0.003_130_8 {
        clamped * 12.92
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    // Guarded: `srgb` lies in `[0.0, 1.0]`.
    let out = (srgb * 255.0).round() as u8;
    out
}

fn relative_luminance(rgb: [u8; 3]) -> f64 {
    0.2126 * srgb_to_linear(rgb[0])
        + 0.7152 * srgb_to_linear(rgb[1])
        + 0.0722 * srgb_to_linear(rgb[2])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_clamps_mixes_and_checks_contrast() {
        let transparent = DecodedImage {
            width: 2,
            height: 1,
            rgba: vec![255, 255, 255, 0, 255, 0, 0, 127],
        };
        assert_eq!(extract_wash_rgb(&transparent), HOUSE_RGB);

        // Two dark opaque pixels average cleanly and stay unclamped below MAX_WASH_LUMINANCE.
        let dark = DecodedImage {
            width: 2,
            height: 1,
            rgba: vec![40, 20, 60, 255, 60, 40, 100, 128],
        };
        assert_eq!(extract_wash_rgb(&dark), [50, 30, 80]);

        // Bright pure white poster scales in linear light down to MAX_WASH_LUMINANCE (0.10 -> ~89).
        let white = DecodedImage {
            width: 2,
            height: 2,
            rgba: [255, 255, 255, 255].repeat(4),
        };
        let wash = extract_wash_rgb(&white);
        assert_eq!(wash, [89, 89, 89]);
        assert!(relative_luminance(wash) <= MAX_WASH_LUMINANCE + 0.005);

        let room = mix_room_rgb(wash);
        assert_eq!(room, [51, 45, 48]);
        assert_eq!(mix_room_rgb([0, 0, 0]), [16, 9, 12]);
        let ivory = [0xF4, 0xE9, 0xD8];
        assert!(wcag_contrast(ivory, room) >= 7.0, "room={room:?}");
        assert!(wcag_contrast(room, ivory) >= 7.0);

        // Bright yellow and mid-bright amber (`lum != 1.0`) verify linear-light scaling.
        let yellow = extract_wash_rgb(&DecodedImage {
            width: 1,
            height: 1,
            rgba: vec![255, 255, 0, 255],
        });
        assert!(relative_luminance(yellow) <= MAX_WASH_LUMINANCE + 0.005);
        let amber = extract_wash_rgb(&DecodedImage {
            width: 1,
            height: 1,
            rgba: vec![200, 150, 100, 255],
        });
        assert_eq!(amber, [113, 83, 54]);
        assert!(relative_luminance(amber) <= MAX_WASH_LUMINANCE + 0.005);
        assert_eq!(linear_to_srgb(0.001), 3);
        assert!((srgb_to_linear(10) - 10.0 / 255.0 / 12.92).abs() < 1e-6);
        assert!((wcag_contrast([0, 0, 0], [255, 255, 255]) - 21.0).abs() < 1e-6);
        assert!((wcag_contrast([0, 0, 0], [10, 10, 10]) - 1.060_71).abs() < 1e-4);
    }
}
