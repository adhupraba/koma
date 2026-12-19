//! The glass backdrop's Gaussian kernel (step 5 design, section 7.6): normalised weights out to 3 σ, folded into
//! pairs of taps that the bilinear sampler reads in one fetch, with a fixed maximum length so the uniform buffer is
//! made once.

/// The largest standard deviation, in quarter-size pixels: the 24-pixel blur token at window scale factor 4.
pub(crate) const MAX_SIGMA: f64 = 24.0;

/// The taps on one side of the widest kernel: 3 × [`MAX_SIGMA`].
pub(crate) const MAX_RADIUS: usize = 72;

/// The stored entries of the widest kernel: the centre plus 36 folded one-side pairs.
pub(crate) const MAX_STORED_TAPS: usize = 1 + MAX_RADIUS / 2;

/// A folded Gaussian kernel as the blur passes read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Kernel {
    /// `(offset, weight)` in texels: `taps[0]` is the centre (offset 0); each later entry is a one-side pair read with
    /// one bilinear fetch on each side; entries from `count` on are zero.
    pub(crate) taps: [[f32; 2]; MAX_STORED_TAPS],
    /// The number of entries in use, the centre included.
    pub(crate) count: u32,
}

/// The normalised one-side weights of a Gaussian of standard deviation `sigma` (index `i` is the weight at distance
/// `i`) and the radius.
/// `sigma` is clamped to 0 to [`MAX_SIGMA`] (NaN as 0); the radius is `ceil(3 sigma)`, so 0 leaves the centre alone.
pub(crate) fn weights(sigma: f64) -> ([f64; MAX_RADIUS + 1], usize) {
    let sigma = if sigma.is_nan() {
        0.0
    } else {
        sigma.clamp(0.0, MAX_SIGMA)
    };
    let radius = to_index((3.0 * sigma).ceil());
    let mut weights = [0.0; MAX_RADIUS + 1];
    weights[0] = 1.0;
    let mut total = 1.0;
    for (distance, weight) in (1_u32..).zip(&mut weights[1..=radius]) {
        let d = f64::from(distance);
        *weight = (-(d * d) / (2.0 * sigma * sigma)).exp();
        total += 2.0 * *weight;
    }
    for weight in &mut weights {
        *weight /= total;
    }
    (weights, radius)
}

/// A radius in `0.0..=72.0` as an index.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a whole number in 0..=MAX_RADIUS
fn to_index(radius: f64) -> usize {
    radius as usize
}

/// The kernel of `sigma` folded in `f64`, and its entry count.
/// A pair `(a, a + 1)` becomes one fetch at `a + w[a + 1] / (w[a] + w[a + 1])` with weight `w[a] + w[a + 1]`, which
/// linear interpolation turns back into the two weights; a pair whose weights both underflow to 0 sits at `a`.
pub(crate) fn folded(sigma: f64) -> ([[f64; 2]; MAX_STORED_TAPS], usize) {
    let (weights, radius) = weights(sigma);
    let pairs = radius.div_ceil(2);
    let mut taps = [[0.0; 2]; MAX_STORED_TAPS];
    taps[0] = [0.0, weights[0]];
    for (pair, (first, tap)) in (1_u32..).step_by(2).zip(&mut taps[1..=pairs]).enumerate() {
        let near = weights[2 * pair + 1];
        let far = weights[2 * pair + 2];
        let weight = near + far;
        let offset = if weight > 0.0 { far / weight } else { 0.0 };
        *tap = [f64::from(first) + offset, weight];
    }
    (taps, 1 + pairs)
}

/// The folded kernel of a Gaussian of standard deviation `sigma_quarter_px` quarter-size pixels.
#[allow(clippy::cast_possible_truncation)] // the shader reads f32; the count is at most MAX_STORED_TAPS
pub(crate) fn kernel(sigma_quarter_px: f64) -> Kernel {
    let (taps, count) = folded(sigma_quarter_px);
    Kernel {
        taps: taps.map(|[offset, weight]| [offset as f32, weight as f32]),
        count: count as u32,
    }
}

#[cfg(test)]
#[allow(
    clippy::float_cmp, // the folded taps and the clamp are exact by construction
    clippy::cast_possible_truncation, // test indices are small
    clippy::cast_possible_wrap // test indices and lengths are small, far below i64::MAX
)]
mod tests {
    use super::*;

    /// The unfolded convolution at `x` of a signal `s` with edge-clamped indices.
    fn unfolded(sigma: f64, s: &[f64], x: i64) -> f64 {
        let (w, r) = weights(sigma);
        let r = r as i64;
        (-r..=r)
            .map(|i| w[i.unsigned_abs() as usize] * s[clamp(x + i, s.len())])
            .sum()
    }

    /// The folded convolution at `x`: each pair read as one linear interpolation, as the bilinear sampler does.
    fn folded_at(sigma: f64, s: &[f64], x: i64) -> f64 {
        let (taps, count) = folded(sigma);
        let lerp = |p: f64| {
            let base = p.floor();
            let t = p - base;
            let i = base as i64;
            s[clamp(i, s.len())] * (1.0 - t) + s[clamp(i + 1, s.len())] * t
        };
        let centre = taps[0][1] * s[clamp(x, s.len())];
        #[allow(clippy::cast_precision_loss)] // test positions are small
        let p = x as f64;
        centre
            + taps[1..count]
                .iter()
                .map(|&[offset, weight]| weight * (lerp(p + offset) + lerp(p - offset)))
                .sum::<f64>()
    }

    #[allow(clippy::cast_sign_loss)] // clamped into 0..len, so never negative
    fn clamp(i: i64, len: usize) -> usize {
        i.clamp(0, len as i64 - 1) as usize
    }

    const SIGMAS: [f64; 7] = [0.25, 0.5, 1.0, 2.5, 6.0, 6.3, 24.0];

    #[test]
    fn kernel_weights_sum_to_one() {
        for sigma in SIGMAS {
            let (w, r) = weights(sigma);
            let total: f64 = w[0] + 2.0 * w[1..=r].iter().sum::<f64>();
            assert!((total - 1.0).abs() < 1e-12, "sigma {sigma}: {total}");
            assert!(w[r + 1..].iter().all(|&v| v == 0.0), "sigma {sigma}");
            let (taps, count) = folded(sigma);
            let stored: f64 = taps[0][1] + 2.0 * taps[1..count].iter().map(|t| t[1]).sum::<f64>();
            assert!((stored - 1.0).abs() < 1e-12, "sigma {sigma}: {stored}");
            let k = kernel(sigma);
            let single: f32 = k.taps[0][1] + 2.0 * k.taps[1..].iter().map(|t| t[1]).sum::<f32>();
            assert!((single - 1.0).abs() < 1e-5, "sigma {sigma}: {single}");
        }
        // The Gaussian itself, normalised: at sigma 1 the radius is 3.
        let (w, r) = weights(1.0);
        assert_eq!(r, 3);
        let raw = [1.0, (-0.5_f64).exp(), (-2.0_f64).exp(), (-4.5_f64).exp()];
        let norm = raw[0] + 2.0 * (raw[1] + raw[2] + raw[3]);
        for i in 0..4 {
            assert!((w[i] - raw[i] / norm).abs() < 1e-15, "tap {i}");
        }
        assert_eq!(weights(2.5).1, 8);
    }

    #[test]
    fn kernel_is_symmetric_and_folding_is_exact() {
        let mut impulse = [0.0; 301];
        impulse[150] = 1.0;
        let ramp: Vec<f64> = (0..301)
            .map(|i| f64::from(i).sin() + 0.01 * f64::from(i))
            .collect();
        for sigma in SIGMAS {
            let (w, r) = weights(sigma);
            for x in 0..301 {
                let d = (x - 150_i64).unsigned_abs() as usize;
                let expected = if d <= r { w[d] } else { 0.0 };
                let got = folded_at(sigma, &impulse, x);
                assert!(
                    (got - expected).abs() < 1e-12,
                    "sigma {sigma} x {x}: {got} vs {expected}"
                );
                let mirrored = folded_at(sigma, &impulse, 300 - x);
                assert!(
                    (got - mirrored).abs() < 1e-12,
                    "sigma {sigma} x {x}: not symmetric"
                );
            }
            // Near both edges, where every index is clamped, and inside a varied signal.
            for x in [0, 1, 5, 150, 295, 299, 300] {
                let got = folded_at(sigma, &ramp, x);
                let expected = unfolded(sigma, &ramp, x);
                assert!(
                    (got - expected).abs() < 1e-12,
                    "sigma {sigma} x {x}: {got} vs {expected}"
                );
            }
            let (taps, count) = folded(sigma);
            assert_eq!(count, 1 + r.div_ceil(2), "sigma {sigma}");
            assert_eq!(taps[0][0], 0.0);
            assert!(
                taps[count..].iter().all(|&t| t == [0.0, 0.0]),
                "sigma {sigma}"
            );
            let k = kernel(sigma);
            assert_eq!(k.count as usize, count);
            for (stored, exact) in k.taps.iter().zip(taps) {
                let narrowed = [exact[0] as f32, exact[1] as f32];
                assert_eq!(*stored, narrowed);
            }
        }
    }

    #[test]
    fn sigma_is_clamped_at_scale_factor_four() {
        let at_max = kernel(24.0);
        assert_eq!(at_max.count, 37);
        assert_eq!(MAX_STORED_TAPS, 37);
        assert_eq!(weights(24.0).1, 72);
        for sigma in [30.0, 1e9, f64::INFINITY] {
            let k = kernel(sigma);
            assert_eq!(k.count, at_max.count);
            assert_eq!(k.taps, at_max.taps);
        }
        // Nothing to blur: no sigma, a negative or a NaN sigma, or one too small to reach a neighbour.
        for sigma in [0.0, -3.0, f64::NAN, 1e-3, 1e-300] {
            let (w, _) = weights(sigma);
            assert_eq!(w[0], 1.0, "sigma {sigma}");
            assert!(w[1..].iter().all(|&v| v == 0.0), "sigma {sigma}");
            let (taps, count) = folded(sigma);
            assert!(
                taps[..count].iter().flatten().all(|v| v.is_finite()),
                "sigma {sigma}"
            );
            assert_eq!(taps[0], [0.0, 1.0]);
            assert!(taps[1..].iter().all(|t| t[1] == 0.0), "sigma {sigma}");
        }
        assert_eq!(weights(0.0).1, 0);
        assert_eq!(weights(1e-3).1, 1);
        assert_eq!(folded(1e-3).0[1], [1.0, 0.0]);
    }
}
