//! Which speaker each channel of a frame belongs to.

use koma_core::ChannelPosition;
use koma_core::ChannelPosition::{
    BackCentre, BackLeft, BackRight, FrontCentre, FrontLeft, FrontRight, LowFrequency, SideLeft,
    SideRight, Unknown,
};

/// Which sound system plays the frames; it decides the channel order (ADR-0037).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKind {
    /// `cpal`'s `PulseAudio` host on Linux, which names a position for each channel.
    PulseAudio,
    /// `cpal`'s ALSA host on Linux, used without a sound server.
    Alsa,
    /// Windows and macOS: only the first two channels are known until spike S4 has run there.
    Other,
}

/// The position of each of the device's `channels`; a channel Koma leaves silent is `Unknown`.
#[must_use]
pub fn output_layout(host: HostKind, channels: usize) -> Vec<ChannelPosition> {
    let known: &[ChannelPosition] = match (host, channels) {
        (_, 1) => &[FrontCentre],
        (HostKind::PulseAudio, 3) => &[FrontLeft, FrontRight, FrontCentre],
        (HostKind::PulseAudio | HostKind::Alsa, 4) => &[FrontLeft, FrontRight, BackLeft, BackRight],
        (HostKind::PulseAudio, 5) => &[FrontLeft, FrontRight, FrontCentre, BackLeft, BackRight],
        (HostKind::PulseAudio, 6..=8) => &[
            FrontLeft,
            FrontRight,
            FrontCentre,
            LowFrequency,
            BackLeft,
            BackRight,
        ],
        (HostKind::Alsa, 6 | 8) => &[
            FrontLeft,
            FrontRight,
            BackLeft,
            BackRight,
            FrontCentre,
            LowFrequency,
        ],
        _ => &[FrontLeft, FrontRight],
    };
    let last: &[ChannelPosition] = match (host, channels) {
        (HostKind::PulseAudio, 7) => &[BackCentre],
        (HostKind::PulseAudio | HostKind::Alsa, 8) => &[SideLeft, SideRight],
        _ => &[],
    };
    padded(&[known, last].concat(), channels)
}

/// The positions to mix a source by: its own when each is known and used once, else the usual ones for its channel
/// count (mono, stereo, 5.1 and 7.1; any other count plays its first two channels).
#[must_use]
pub fn input_layout(positions: &[ChannelPosition]) -> Vec<ChannelPosition> {
    let usable = positions
        .iter()
        .enumerate()
        .all(|(index, position)| *position != Unknown && !positions[..index].contains(position));
    if usable {
        return positions.to_vec();
    }
    let usual: &[ChannelPosition] = match positions.len() {
        1 => &[FrontCentre],
        6 => &[
            FrontLeft,
            FrontRight,
            FrontCentre,
            LowFrequency,
            BackLeft,
            BackRight,
        ],
        8 => &[
            FrontLeft,
            FrontRight,
            FrontCentre,
            LowFrequency,
            BackLeft,
            BackRight,
            SideLeft,
            SideRight,
        ],
        _ => &[FrontLeft, FrontRight],
    };
    padded(usual, positions.len())
}

/// `known`, cut or filled up with `Unknown` to `channels` entries.
fn padded(known: &[ChannelPosition], channels: usize) -> Vec<ChannelPosition> {
    known
        .iter()
        .copied()
        .chain(std::iter::repeat(Unknown))
        .take(channels)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulseaudio_positions_follow_its_table() {
        let layout = |channels| output_layout(HostKind::PulseAudio, channels);
        let (l, r, c, lfe) = (FrontLeft, FrontRight, FrontCentre, LowFrequency);
        let (bl, br, sl, sr) = (BackLeft, BackRight, SideLeft, SideRight);
        assert_eq!(layout(1), [c]);
        assert_eq!(layout(2), [l, r]);
        assert_eq!(layout(3), [l, r, c]);
        assert_eq!(layout(4), [l, r, bl, br]);
        assert_eq!(layout(5), [l, r, c, bl, br]);
        assert_eq!(layout(6), [l, r, c, lfe, bl, br]);
        assert_eq!(layout(7), [l, r, c, lfe, bl, br, BackCentre]);
        assert_eq!(layout(8), [l, r, c, lfe, bl, br, sl, sr]);
    }

    #[test]
    fn alsa_positions_put_the_rear_pair_before_the_centre() {
        let layout = |channels| output_layout(HostKind::Alsa, channels);
        let (l, r, c, lfe) = (FrontLeft, FrontRight, FrontCentre, LowFrequency);
        let (bl, br, sl, sr) = (BackLeft, BackRight, SideLeft, SideRight);
        assert_eq!(layout(1), [c]);
        assert_eq!(layout(2), [l, r]);
        assert_eq!(layout(4), [l, r, bl, br]);
        assert_eq!(layout(6), [l, r, bl, br, c, lfe]);
        assert_eq!(layout(8), [l, r, bl, br, c, lfe, sl, sr]);
    }

    #[test]
    fn other_devices_use_their_first_two_channels() {
        assert_eq!(output_layout(HostKind::Other, 1), [FrontCentre]);
        assert_eq!(output_layout(HostKind::Other, 2), [FrontLeft, FrontRight]);
        for (host, channels) in [
            (HostKind::Other, 4),
            (HostKind::Other, 6),
            (HostKind::Other, 8),
            (HostKind::Alsa, 3),
            (HostKind::Alsa, 5),
            (HostKind::Alsa, 7),
            (HostKind::PulseAudio, 9),
        ] {
            let layout = output_layout(host, channels);
            assert_eq!(layout.len(), channels);
            assert_eq!(layout[..2], [FrontLeft, FrontRight]);
            assert!(layout[2..].iter().all(|position| *position == Unknown));
        }
        assert_eq!(output_layout(HostKind::Other, 0), []);
    }

    #[test]
    fn known_source_positions_are_kept() {
        let surround = [FrontLeft, FrontRight, FrontCentre, SideLeft, SideRight];
        assert_eq!(input_layout(&surround), surround);
        assert_eq!(
            input_layout(&[FrontRight, FrontLeft]),
            [FrontRight, FrontLeft]
        );
    }

    #[test]
    fn unusable_source_positions_are_replaced_by_the_usual_ones() {
        assert_eq!(input_layout(&[Unknown]), [FrontCentre]);
        assert_eq!(
            input_layout(&[FrontLeft, FrontLeft]),
            [FrontLeft, FrontRight]
        );
        assert_eq!(
            input_layout(&[Unknown; 3]),
            [FrontLeft, FrontRight, Unknown]
        );
        let pulse = |channels| output_layout(HostKind::PulseAudio, channels);
        assert_eq!(input_layout(&[Unknown; 6]), pulse(6));
        assert_eq!(input_layout(&[Unknown; 8]), pulse(8));
    }
}
