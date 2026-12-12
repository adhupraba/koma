//! Mixes a source's channels into the device's.

use std::f32::consts::FRAC_1_SQRT_2;

use koma_core::ChannelPosition::{
    self, BackCentre, BackLeft, BackRight, BinauralLeft, BinauralRight, BottomFrontCentre,
    BottomFrontLeft, BottomFrontRight, FrontCentre, FrontLeft, FrontLeftOfCentre, FrontRight,
    FrontRightOfCentre, LowFrequency, LowFrequency2, SideLeft, SideRight, SideSurroundLeft,
    SideSurroundRight, StereoLeft, StereoRight, SurroundDirectLeft, SurroundDirectRight,
    TopBackCentre, TopBackLeft, TopBackRight, TopCentre, TopFrontCentre, TopFrontLeft,
    TopFrontRight, TopSideLeft, TopSideRight, TopSurroundLeft, TopSurroundRight, WideLeft,
    WideRight,
};

use crate::layout::input_layout;

/// Half the power: −3 dB, ITU-R BS.775's factor for the centre and the surrounds in a stereo downmix.
const HALF_POWER: f32 = FRAC_1_SQRT_2;

/// One way to play a channel whose own speaker is missing: the speakers it goes to, with their gains.
type Route = &'static [(ChannelPosition, f32)];

/// A gain for each pair of a source channel and a device channel.
#[derive(Debug, Clone)]
pub struct Mixer {
    inputs: usize,
    /// One row per device channel, each with one gain per source channel.
    rows: Vec<Vec<f32>>,
}

impl Mixer {
    /// A mixer from a source's channels to the device's. Source positions that cannot be used as they are become the
    /// usual ones for the channel count ([`input_layout`]).
    #[must_use]
    pub fn new(input: &[ChannelPosition], output: &[ChannelPosition]) -> Self {
        let input = input_layout(input);
        let mut rows = vec![vec![0.0; input.len()]; output.len()];
        for (source, position) in input.iter().enumerate() {
            for (target, gain) in spread(*position, &input, output) {
                for (row, place) in rows.iter_mut().zip(output) {
                    if *place == target {
                        row[source] = gain;
                    }
                }
            }
        }
        Self {
            inputs: input.len(),
            rows,
        }
    }

    /// Appends the mix of `input`'s whole frames to `out`. A sample that is not a finite number counts as silence.
    pub fn mix(&self, input: &[f32], out: &mut Vec<f32>) {
        for frame in input.chunks_exact(self.inputs.max(1)) {
            for row in &self.rows {
                let sum = row.iter().zip(frame).map(|(gain, sample)| {
                    if sample.is_finite() {
                        gain * sample
                    } else {
                        0.0
                    }
                });
                out.push(sum.sum());
            }
        }
    }
}

/// The device channels that play `position`, with their gains; none when the channel is dropped.
fn spread(
    position: ChannelPosition,
    input: &[ChannelPosition],
    output: &[ChannelPosition],
) -> Vec<(ChannelPosition, f32)> {
    let has = |place: &ChannelPosition| output.contains(place);
    let Some((base, level)) = base(position) else {
        return Vec::new();
    };
    if has(&base) {
        return vec![(base, level)];
    }
    routes(base)
        .iter()
        .find(|route| route.iter().all(|(place, _)| has(place)))
        .map(|route| {
            // A pair that moves onto a pair the source also has joins it at half its power.
            let pairs = [SideLeft, SideRight, BackLeft, BackRight];
            let shared = pairs.contains(&base)
                && route
                    .iter()
                    .any(|(place, _)| pairs.contains(place) && input.contains(place));
            let level = if shared { level * HALF_POWER } else { level };
            route
                .iter()
                .map(|(place, gain)| (*place, gain * level))
                .collect()
        })
        .unwrap_or_default()
}

/// The ear-level speaker closest to `position`, with a gain; `None` for a channel of unknown place.
fn base(position: ChannelPosition) -> Option<(ChannelPosition, f32)> {
    Some(match position {
        FrontLeft | FrontLeftOfCentre | StereoLeft | WideLeft | BinauralLeft => (FrontLeft, 1.0),
        FrontRight | FrontRightOfCentre | StereoRight | WideRight | BinauralRight => {
            (FrontRight, 1.0)
        }
        FrontCentre => (FrontCentre, 1.0),
        LowFrequency | LowFrequency2 => (LowFrequency, 1.0),
        BackLeft => (BackLeft, 1.0),
        BackRight => (BackRight, 1.0),
        BackCentre => (BackCentre, 1.0),
        SideLeft | SurroundDirectLeft | SideSurroundLeft => (SideLeft, 1.0),
        SideRight | SurroundDirectRight | SideSurroundRight => (SideRight, 1.0),
        TopFrontLeft | BottomFrontLeft => (FrontLeft, HALF_POWER),
        TopFrontRight | BottomFrontRight => (FrontRight, HALF_POWER),
        TopCentre | TopFrontCentre | BottomFrontCentre => (FrontCentre, HALF_POWER),
        TopBackLeft => (BackLeft, HALF_POWER),
        TopBackRight => (BackRight, HALF_POWER),
        TopBackCentre => (BackCentre, HALF_POWER),
        TopSideLeft | TopSurroundLeft => (SideLeft, HALF_POWER),
        TopSideRight | TopSurroundRight => (SideRight, HALF_POWER),
        // `Unknown`, and positions `koma-core` may add later.
        _ => return None,
    })
}

/// Where an ear-level channel goes when the device lacks its speaker, best way first. Low frequencies are dropped.
fn routes(base: ChannelPosition) -> &'static [Route] {
    match base {
        FrontLeft | FrontRight => &[&[(FrontCentre, HALF_POWER)]],
        FrontCentre => &[&[(FrontLeft, HALF_POWER), (FrontRight, HALF_POWER)]],
        SideLeft => &[
            &[(BackLeft, 1.0)],
            &[(FrontLeft, HALF_POWER)],
            &[(FrontCentre, 0.5)],
        ],
        SideRight => &[
            &[(BackRight, 1.0)],
            &[(FrontRight, HALF_POWER)],
            &[(FrontCentre, 0.5)],
        ],
        BackLeft => &[
            &[(SideLeft, 1.0)],
            &[(FrontLeft, HALF_POWER)],
            &[(FrontCentre, 0.5)],
        ],
        BackRight => &[
            &[(SideRight, 1.0)],
            &[(FrontRight, HALF_POWER)],
            &[(FrontCentre, 0.5)],
        ],
        BackCentre => &[
            &[(BackLeft, HALF_POWER), (BackRight, HALF_POWER)],
            &[(SideLeft, HALF_POWER), (SideRight, HALF_POWER)],
            &[(FrontLeft, 0.5), (FrontRight, 0.5)],
            &[(FrontCentre, 0.5)],
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use koma_core::ChannelPosition::Unknown;

    use super::*;

    const STEREO: [ChannelPosition; 2] = [FrontLeft, FrontRight];
    const BACK_5_1: [ChannelPosition; 6] = [
        FrontLeft,
        FrontRight,
        FrontCentre,
        LowFrequency,
        BackLeft,
        BackRight,
    ];
    const FULL_7_1: [ChannelPosition; 8] = [
        FrontLeft,
        FrontRight,
        FrontCentre,
        LowFrequency,
        BackLeft,
        BackRight,
        SideLeft,
        SideRight,
    ];
    const SIDE_5_1: [ChannelPosition; 6] = [
        FrontLeft,
        FrontRight,
        FrontCentre,
        LowFrequency,
        SideLeft,
        SideRight,
    ];

    /// What one full-scale sample on the source channel at `position` gives on each device channel.
    fn impulse(
        position: ChannelPosition,
        input: &[ChannelPosition],
        output: &[ChannelPosition],
    ) -> Vec<f32> {
        let frame: Vec<f32> = input
            .iter()
            .map(|place| if *place == position { 1.0 } else { 0.0 })
            .collect();
        let mut out = Vec::new();
        Mixer::new(input, output).mix(&frame, &mut out);
        out
    }

    fn close(left: &[f32], right: &[f32]) -> bool {
        left.len() == right.len() && left.iter().zip(right).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    #[test]
    fn equal_layouts_are_copied_exactly() {
        let frames: Vec<f32> = (0..16u8).map(|n| f32::from(n) / 17.0 - 0.4).collect();
        let mut out = vec![0.75];
        Mixer::new(&FULL_7_1, &FULL_7_1).mix(&frames, &mut out);
        assert_eq!(out[..1], [0.75]);
        assert_eq!(out[1..], frames);
    }

    #[test]
    fn surround_folds_down_to_stereo() {
        let h = HALF_POWER;
        for (layout, left, right) in [
            (SIDE_5_1, SideLeft, SideRight),
            (BACK_5_1, BackLeft, BackRight),
        ] {
            assert_eq!(impulse(FrontLeft, &layout, &STEREO), [1.0, 0.0]);
            assert_eq!(impulse(FrontRight, &layout, &STEREO), [0.0, 1.0]);
            assert_eq!(impulse(FrontCentre, &layout, &STEREO), [h, h]);
            assert_eq!(impulse(LowFrequency, &layout, &STEREO), [0.0, 0.0]);
            assert_eq!(impulse(left, &layout, &STEREO), [h, 0.0]);
            assert_eq!(impulse(right, &layout, &STEREO), [0.0, h]);
        }
    }

    #[test]
    fn a_side_pair_and_a_back_pair_stand_in_for_each_other() {
        assert_eq!(impulse(SideLeft, &SIDE_5_1, &BACK_5_1)[4..], [1.0, 0.0]);
        assert_eq!(impulse(SideRight, &SIDE_5_1, &BACK_5_1)[4..], [0.0, 1.0]);
        assert_eq!(impulse(BackLeft, &BACK_5_1, &SIDE_5_1)[4..], [1.0, 0.0]);
        assert_eq!(impulse(BackRight, &BACK_5_1, &SIDE_5_1)[4..], [0.0, 1.0]);
    }

    #[test]
    fn two_pairs_on_one_pair_add_the_moved_one_at_half_power() {
        let h = HALF_POWER;
        assert_eq!(impulse(SideLeft, &FULL_7_1, &BACK_5_1)[4..], [h, 0.0]);
        assert_eq!(impulse(SideRight, &FULL_7_1, &BACK_5_1)[4..], [0.0, h]);
        assert_eq!(impulse(BackLeft, &FULL_7_1, &BACK_5_1)[4..], [1.0, 0.0]);
        assert_eq!(impulse(BackLeft, &FULL_7_1, &SIDE_5_1)[4..], [h, 0.0]);
        assert_eq!(impulse(BackRight, &FULL_7_1, &SIDE_5_1)[4..], [0.0, h]);
        // On a stereo device nothing moves onto the other pair, so both keep their own gain.
        assert_eq!(impulse(SideLeft, &FULL_7_1, &STEREO), [h, 0.0]);
    }

    #[test]
    fn the_back_centre_uses_the_nearest_speakers() {
        let h = HALF_POWER;
        let input = [FrontLeft, FrontRight, BackCentre];
        assert_eq!(impulse(BackCentre, &input, &input), [0.0, 0.0, 1.0]);
        assert_eq!(impulse(BackCentre, &input, &BACK_5_1)[4..], [h, h]);
        assert_eq!(impulse(BackCentre, &input, &SIDE_5_1)[4..], [h, h]);
        assert_eq!(impulse(BackCentre, &input, &STEREO), [0.5, 0.5]);
        assert_eq!(impulse(BackCentre, &input, &[FrontCentre]), [0.5]);
    }

    #[test]
    fn mono_and_stereo_convert_both_ways() {
        let h = HALF_POWER;
        assert_eq!(impulse(FrontCentre, &[FrontCentre], &STEREO), [h, h]);
        assert_eq!(impulse(FrontLeft, &STEREO, &[FrontCentre]), [h]);
        assert_eq!(impulse(FrontRight, &STEREO, &[FrontCentre]), [h]);
        for place in [SideLeft, SideRight] {
            assert_eq!(impulse(place, &SIDE_5_1, &[FrontCentre]), [0.5]);
        }
        for place in [BackLeft, BackRight] {
            assert_eq!(impulse(place, &BACK_5_1, &[FrontCentre]), [0.5]);
        }
        assert_eq!(
            impulse(FrontLeft, &STEREO, &FULL_7_1),
            [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn unusual_positions_play_on_the_nearest_speaker() {
        let h = HALF_POWER;
        let output = [
            FrontLeft,
            FrontRight,
            FrontCentre,
            LowFrequency,
            BackLeft,
            BackRight,
            SideLeft,
            SideRight,
            BackCentre,
        ];
        for (position, nearest, gain) in [
            (FrontLeftOfCentre, FrontLeft, 1.0),
            (StereoLeft, FrontLeft, 1.0),
            (WideLeft, FrontLeft, 1.0),
            (BinauralLeft, FrontLeft, 1.0),
            (FrontRightOfCentre, FrontRight, 1.0),
            (StereoRight, FrontRight, 1.0),
            (WideRight, FrontRight, 1.0),
            (BinauralRight, FrontRight, 1.0),
            (LowFrequency2, LowFrequency, 1.0),
            (SurroundDirectLeft, SideLeft, 1.0),
            (SideSurroundLeft, SideLeft, 1.0),
            (SurroundDirectRight, SideRight, 1.0),
            (SideSurroundRight, SideRight, 1.0),
            (TopFrontLeft, FrontLeft, h),
            (BottomFrontLeft, FrontLeft, h),
            (TopFrontRight, FrontRight, h),
            (BottomFrontRight, FrontRight, h),
            (TopCentre, FrontCentre, h),
            (TopFrontCentre, FrontCentre, h),
            (BottomFrontCentre, FrontCentre, h),
            (TopBackLeft, BackLeft, h),
            (TopBackRight, BackRight, h),
            (TopBackCentre, BackCentre, h),
            (TopSideLeft, SideLeft, h),
            (TopSurroundLeft, SideLeft, h),
            (TopSideRight, SideRight, h),
            (TopSurroundRight, SideRight, h),
        ] {
            let expected: Vec<f32> = output
                .iter()
                .map(|place| if *place == nearest { gain } else { 0.0 })
                .collect();
            let got = impulse(position, &[position], &output);
            assert!(close(&got, &expected), "{position:?}: {got:?}");
        }
        // A raised side channel loses the height's and the fold's share.
        assert!(close(
            &impulse(TopSideLeft, &[TopSideLeft], &STEREO),
            &[0.5, 0.0]
        ));
    }

    #[test]
    fn unknown_channels_are_silent() {
        let mut out = Vec::new();
        Mixer::new(&[Unknown; 3], &[FrontLeft, FrontRight, Unknown])
            .mix(&[0.25, 0.5, 1.0], &mut out);
        assert_eq!(out, [0.25, 0.5, 0.0]);
    }

    #[test]
    fn samples_that_are_not_numbers_become_silence() {
        let mut out = Vec::new();
        let mixer = Mixer::new(&STEREO, &STEREO);
        mixer.mix(&[f32::NAN, 0.5, f32::INFINITY, f32::NEG_INFINITY], &mut out);
        assert_eq!(out, [0.0, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn incomplete_frames_and_sources_without_channels_give_nothing() {
        let mut out = Vec::new();
        Mixer::new(&STEREO, &STEREO).mix(&[0.5], &mut out);
        assert_eq!(out, []);
        Mixer::new(&[], &STEREO).mix(&[], &mut out);
        assert_eq!(out, []);
    }
}
