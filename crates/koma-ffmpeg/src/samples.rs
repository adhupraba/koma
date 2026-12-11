//! Conversion of decoded audio samples to 32-bit float.

use crate::formats::{SampleFormat, SampleKind};

/// The first `N` bytes of `bytes`, zero-padded when there are fewer.
fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    let n = bytes.len().min(N);
    out[..n].copy_from_slice(&bytes[..n]);
    out
}

/// One sample of type `kind` in native byte order, as a float: unsigned 8-bit values are centred on 128 and
/// scaled by 128, signed integers by 2^(bits - 1), 32-bit floats are kept and 64-bit floats are narrowed.
/// `bytes` holds one sample; missing bytes read as zero.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "the result is a 32-bit float: 64-bit values are narrowed on purpose"
)]
pub(crate) fn sample_to_f32(kind: SampleKind, bytes: &[u8]) -> f32 {
    match kind {
        SampleKind::U8 => (f32::from(array::<1>(bytes)[0]) - 128.0) / 128.0,
        SampleKind::S16 => f32::from(i16::from_ne_bytes(array(bytes))) / 32768.0,
        SampleKind::S32 => (f64::from(i32::from_ne_bytes(array(bytes))) / 2_147_483_648.0) as f32,
        SampleKind::S64 => {
            (i64::from_ne_bytes(array(bytes)) as f64 / 9_223_372_036_854_775_808.0) as f32
        }
        SampleKind::F32 => f32::from_ne_bytes(array(bytes)),
        SampleKind::F64 => f64::from_ne_bytes(array(bytes)) as f32,
    }
}

/// Converts the whole samples of `src` (type `kind`) and writes sample `k` to `out[first + k * step]` while that
/// index is in range; a trailing partial sample is ignored. Returns the number of samples written. A `step` of 0
/// counts as 1.
pub(crate) fn write_interleaved(
    kind: SampleKind,
    src: &[u8],
    first: usize,
    step: usize,
    out: &mut [f32],
) -> usize {
    out.iter_mut()
        .skip(first)
        .step_by(step.max(1))
        .zip(src.chunks_exact(kind.bytes()))
        .map(|(slot, bytes)| *slot = sample_to_f32(kind, bytes))
        .count()
}

/// The bytes of one audio plane (planar) or of the whole buffer (packed) holding `samples` samples per channel
/// of `channels` channels.
pub(crate) const fn audio_plane_len(
    format: SampleFormat,
    channels: usize,
    samples: usize,
) -> usize {
    let one = samples.saturating_mul(format.kind.bytes());
    if format.planar {
        one
    } else {
        one.saturating_mul(channels)
    }
}

/// How many planes a frame of `channels` channels in `format` has: one per channel when it is planar, else one.
pub(crate) const fn audio_planes(format: SampleFormat, channels: usize) -> usize {
    if format.planar { channels } else { 1 }
}

#[cfg(test)]
#[expect(
    clippy::float_cmp,
    reason = "every compared value is an exact binary fraction"
)]
mod tests {
    use super::*;

    fn s16(values: &[i16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    fn f64s(values: &[f64]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    #[test]
    fn samples_scale_to_unit_range() {
        let f = sample_to_f32;
        assert_eq!(f(SampleKind::U8, &[0]), -1.0);
        assert_eq!(f(SampleKind::U8, &[128]), 0.0);
        assert_eq!(f(SampleKind::U8, &[255]), 0.992_187_5);
        assert_eq!(f(SampleKind::S16, &i16::MIN.to_ne_bytes()), -1.0);
        assert_eq!(f(SampleKind::S16, &16384i16.to_ne_bytes()), 0.5);
        assert_eq!(f(SampleKind::S32, &i32::MIN.to_ne_bytes()), -1.0);
        assert_eq!(f(SampleKind::S32, &(1i32 << 30).to_ne_bytes()), 0.5);
        assert_eq!(f(SampleKind::S64, &i64::MIN.to_ne_bytes()), -1.0);
        assert_eq!(f(SampleKind::S64, &(1i64 << 62).to_ne_bytes()), 0.5);
        assert_eq!(f(SampleKind::F32, &0.25f32.to_ne_bytes()), 0.25);
        assert_eq!(f(SampleKind::F64, &(-0.75f64).to_ne_bytes()), -0.75);
    }

    #[test]
    fn packed_samples_are_copied() {
        let mut out = [0.0; 4];
        let n = write_interleaved(
            SampleKind::S16,
            &s16(&[1000, -1000, 2000, -2000]),
            0,
            1,
            &mut out,
        );
        assert_eq!(n, 4);
        assert_eq!(
            out,
            [
                1000.0 / 32768.0,
                -1000.0 / 32768.0,
                2000.0 / 32768.0,
                -2000.0 / 32768.0
            ]
        );
    }

    #[test]
    fn planes_are_interleaved() {
        let mut out = [0.0; 4];
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[16384, -16384]), 0, 2, &mut out),
            2
        );
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[8192, -8192]), 1, 2, &mut out),
            2
        );
        assert_eq!(out, [0.5, 0.25, -0.5, -0.25]);

        let mut out = [0.0; 4];
        write_interleaved(SampleKind::F64, &f64s(&[1.0, 2.0]), 0, 2, &mut out);
        write_interleaved(SampleKind::F64, &f64s(&[3.0, 4.0]), 1, 2, &mut out);
        assert_eq!(out, [1.0, 3.0, 2.0, 4.0]);
    }

    #[test]
    fn writes_stop_at_the_end() {
        let mut out = [0.0; 3];
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[1, 2, 3, 4]), 0, 1, &mut out),
            3
        );
        let mut out = [0.0; 8];
        assert_eq!(
            write_interleaved(SampleKind::S16, &[1, 0, 2, 0, 3], 0, 1, &mut out),
            2
        );
        let mut out = [0.0; 4];
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[1, 2, 3]), 3, 2, &mut out),
            1
        );
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[1, 2]), 9, 1, &mut out),
            0
        );
        assert_eq!(
            write_interleaved(SampleKind::S16, &s16(&[1, 2]), 0, 0, &mut out),
            2
        );
    }

    #[test]
    fn plane_lengths() {
        let packed = SampleFormat {
            kind: SampleKind::S16,
            planar: false,
        };
        let planar = SampleFormat {
            kind: SampleKind::F32,
            planar: true,
        };
        assert_eq!(audio_plane_len(packed, 2, 10), 40);
        assert_eq!(audio_plane_len(planar, 6, 10), 40);
        assert_eq!(audio_planes(packed, 6), 1);
        assert_eq!(audio_planes(planar, 6), 6);
    }
}
