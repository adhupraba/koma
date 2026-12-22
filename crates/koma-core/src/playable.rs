//! The Playable: what the engine plays (ADR-0012).
//!
//! A Playable is a list of segments (ranges of files) played one after another, with chapters and tracks. Playable
//! time runs from zero to the sum of the segments' lengths; each segment maps it onto its own file's time.

use std::collections::HashSet;

use crate::{MediaTime, VPath};

/// A range of one file, from `start` to `end` in the file's own time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// The file.
    pub location: VPath,
    /// Where the segment begins in the file; at least zero.
    pub start: MediaTime,
    /// Where the segment ends in the file; after `start`.
    pub end: MediaTime,
}

/// A chapter mark.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chapter {
    /// Where the chapter begins, in Playable time.
    pub start: MediaTime,
    /// The chapter's title, if the source names it.
    pub title: Option<String>,
}

/// A track's id, unique within one Playable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackId(pub u32);

/// What a track carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackKind {
    /// Pictures.
    Video,
    /// Sound.
    Audio,
    /// Subtitles.
    Subtitle,
}

/// Where the data of a track comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackSource {
    /// Inside the segments' files: for each segment, the container's stream index of the track, or `None` when that
    /// part lacks it.
    Embedded(Vec<Option<u32>>),
    /// A file of its own beside the film. Only a Playable of one segment can have one.
    Sidecar(VPath),
}

/// A track of the Playable and where it is found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// The track's id.
    pub id: TrackId,
    /// What the track carries.
    pub kind: TrackKind,
    /// The language as a BCP 47 tag; a tag that is not known is kept in lower case. The case of a tag can differ from
    /// its source's, so matching must ignore case.
    pub language: Option<String>,
    /// The track's title, from the container or given with a sidecar file.
    pub title: Option<String>,
    /// The container marks the track as default; a sidecar never is.
    pub default: bool,
    /// The container or the sidecar file marks the track as forced.
    pub forced: bool,
    /// The container or the sidecar file marks the track as made for people who are deaf or hard of hearing.
    pub hearing_impaired: bool,
    /// Where the track's data comes from.
    pub source: TrackSource,
}

impl Track {
    /// The container stream of the track in segment `segment`; `None` when that part lacks it, for a segment there
    /// is no entry for, and for a sidecar.
    #[must_use]
    pub fn stream(&self, segment: usize) -> Option<u32> {
        match &self.source {
            TrackSource::Embedded(streams) => streams.get(segment).copied().flatten(),
            TrackSource::Sidecar(_) => None,
        }
    }
}

/// A Playable time resolved to a segment and a time in that segment's file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Located {
    /// The segment's index.
    pub segment: usize,
    /// The time in the segment's file.
    pub file_time: MediaTime,
}

/// Segments, chapters and tracks, checked to be consistent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playable {
    segments: Vec<Segment>,
    /// Where each segment starts in Playable time; same length as `segments`, first entry zero.
    offsets: Vec<MediaTime>,
    duration: MediaTime,
    chapters: Vec<Chapter>,
    tracks: Vec<Track>,
}

impl Playable {
    /// Builds a Playable from its parts.
    ///
    /// # Errors
    /// Fails when there is no segment, a segment does not satisfy `0 <= start < end`, the total length does not
    /// fit in a `MediaTime`, chapter starts are not strictly increasing or fall outside `[0, duration)`, a track
    /// id repeats, an embedded track does not list one stream entry per segment, or there is a sidecar track and
    /// more than one segment.
    pub fn new(
        segments: Vec<Segment>,
        chapters: Vec<Chapter>,
        tracks: Vec<Track>,
    ) -> Result<Playable, PlayableError> {
        if segments.is_empty() {
            return Err(PlayableError::NoSegments);
        }
        let mut offsets = Vec::with_capacity(segments.len());
        let mut duration = MediaTime::ZERO;
        for (index, segment) in segments.iter().enumerate() {
            if segment.start < MediaTime::ZERO || segment.end <= segment.start {
                return Err(PlayableError::InvalidSegment { index });
            }
            offsets.push(duration);
            // Cannot overflow: 0 <= start < end.
            let length = MediaTime::from_nanos(segment.end.as_nanos() - segment.start.as_nanos());
            duration = duration.checked_add(length).ok_or(PlayableError::TooLong)?;
        }
        let mut previous: Option<MediaTime> = None;
        for (index, chapter) in chapters.iter().enumerate() {
            if previous.is_some_and(|start| chapter.start <= start) {
                return Err(PlayableError::ChapterOutOfOrder { index });
            }
            if chapter.start < MediaTime::ZERO || chapter.start >= duration {
                return Err(PlayableError::ChapterOutOfRange { index });
            }
            previous = Some(chapter.start);
        }
        let mut seen = HashSet::new();
        for track in &tracks {
            if !seen.insert(track.id) {
                return Err(PlayableError::DuplicateTrack { id: track.id });
            }
            match &track.source {
                TrackSource::Embedded(streams) if streams.len() != segments.len() => {
                    return Err(PlayableError::StreamCountMismatch { id: track.id });
                }
                TrackSource::Sidecar(_) if segments.len() != 1 => {
                    return Err(PlayableError::SidecarSegments { id: track.id });
                }
                TrackSource::Embedded(_) | TrackSource::Sidecar(_) => {}
            }
        }
        Ok(Playable {
            segments,
            offsets,
            duration,
            chapters,
            tracks,
        })
    }

    /// The segments, in playing order.
    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// The chapters, in order.
    #[must_use]
    pub fn chapters(&self) -> &[Chapter] {
        &self.chapters
    }

    /// The tracks.
    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// The total length: the sum of the segments' lengths.
    #[must_use]
    pub fn duration(&self) -> MediaTime {
        self.duration
    }

    /// Where segment `segment` starts in Playable time, or `None` if there is no such segment.
    #[must_use]
    pub fn segment_start(&self, segment: usize) -> Option<MediaTime> {
        self.offsets.get(segment).copied()
    }

    /// The segment and file time that Playable time `time` falls on, with `time` clamped to `[0, duration]`.
    ///
    /// A time on a boundary belongs to the segment that starts there; `duration` maps to the end of the last
    /// segment.
    #[must_use]
    pub fn locate(&self, time: MediaTime) -> Located {
        let time = time.clamp(MediaTime::ZERO, self.duration);
        // At least 1, because the first offset is zero and `time` is not negative; so the index is in range.
        let segment = self.offsets.partition_point(|offset| *offset <= time) - 1;
        let start = self.segments[segment].start.as_nanos();
        let offset = self.offsets[segment].as_nanos();
        Located {
            segment,
            file_time: MediaTime::from_nanos(start + (time.as_nanos() - offset)),
        }
    }

    /// The Playable time of `file_time` in segment `segment`, or `None` if there is no such segment or the time
    /// lies outside `[start, end]` of that segment.
    #[must_use]
    pub fn playable_time(&self, segment: usize, file_time: MediaTime) -> Option<MediaTime> {
        let part = self.segments.get(segment)?;
        if file_time < part.start || file_time > part.end {
            return None;
        }
        let offset = self.offsets[segment].as_nanos();
        Some(MediaTime::from_nanos(
            offset + (file_time.as_nanos() - part.start.as_nanos()),
        ))
    }

    /// The index of the chapter playing at `time`, or `None` before the first chapter or without chapters.
    #[must_use]
    pub fn chapter_at(&self, time: MediaTime) -> Option<usize> {
        self.chapters
            .partition_point(|chapter| chapter.start <= time)
            .checked_sub(1)
    }
}

/// Why [`Playable::new`] rejected its parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PlayableError {
    /// There is no segment.
    #[error("a playable needs at least one segment")]
    NoSegments,
    /// A segment does not satisfy `0 <= start < end`.
    #[error("segment {index} does not satisfy 0 <= start < end")]
    InvalidSegment {
        /// The segment's index.
        index: usize,
    },
    /// The total length does not fit in a `MediaTime`.
    #[error("the playable is longer than the time range allows")]
    TooLong,
    /// A chapter does not start after the previous one.
    #[error("chapter {index} does not start after the previous one")]
    ChapterOutOfOrder {
        /// The chapter's index.
        index: usize,
    },
    /// A chapter starts before zero or at or after the end.
    #[error("chapter {index} starts outside the playable")]
    ChapterOutOfRange {
        /// The chapter's index.
        index: usize,
    },
    /// Two tracks have the same id.
    #[error("track {} appears twice", id.0)]
    DuplicateTrack {
        /// The repeated id.
        id: TrackId,
    },
    /// An embedded track does not list one stream entry per segment.
    #[error("track {} does not list one stream per segment", id.0)]
    StreamCountMismatch {
        /// The track's id.
        id: TrackId,
    },
    /// A playable of several segments has a sidecar track.
    #[error("track {}: a sidecar needs a playable of one segment", id.0)]
    SidecarSegments {
        /// The track's id.
        id: TrackId,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SourceId, VPath};

    fn s(secs: i64) -> MediaTime {
        MediaTime::from_millis(secs * 1000).unwrap()
    }

    fn ns(nanos: i64) -> MediaTime {
        MediaTime::from_nanos(nanos)
    }

    fn segment(start: i64, end: i64) -> Segment {
        Segment {
            location: VPath::new(SourceId(1), "a.mkv").unwrap(),
            start: s(start),
            end: s(end),
        }
    }

    fn track(id: u32, streams: usize) -> Track {
        Track {
            id: TrackId(id),
            kind: TrackKind::Audio,
            language: Some("eng".to_owned()),
            title: None,
            default: true,
            forced: false,
            hearing_impaired: false,
            source: TrackSource::Embedded(vec![Some(1); streams]),
        }
    }

    fn sidecar(id: u32) -> Track {
        Track {
            kind: TrackKind::Subtitle,
            source: TrackSource::Sidecar(VPath::new(SourceId(1), "a.srt").unwrap()),
            ..track(id, 0)
        }
    }

    fn chapter(secs: i64) -> Chapter {
        Chapter {
            start: s(secs),
            title: None,
        }
    }

    fn two_parts() -> Playable {
        Playable::new(
            vec![segment(10, 70), segment(0, 30)],
            vec![chapter(5), chapter(40)],
            vec![track(1, 2)],
        )
        .unwrap()
    }

    #[test]
    fn duration_and_offsets_follow_the_segments() {
        let p = two_parts();
        assert_eq!(p.duration(), s(90));
        assert_eq!(
            (p.segment_start(0), p.segment_start(1), p.segment_start(2)),
            (Some(s(0)), Some(s(60)), None)
        );
    }

    #[test]
    fn locate_maps_and_clamps() {
        let p = two_parts();
        let at = |t| {
            let located = p.locate(t);
            (located.segment, located.file_time)
        };
        assert_eq!(at(s(0)), (0, s(10)));
        assert_eq!(
            at(s(60).checked_sub(ns(1)).unwrap()),
            (0, s(70).checked_sub(ns(1)).unwrap())
        );
        assert_eq!(at(s(60)), (1, s(0)));
        assert_eq!(at(s(90)), (1, s(30)));
        assert_eq!(at(ns(-1)), (0, s(10)));
        assert_eq!(at(s(90).checked_add(ns(1)).unwrap()), (1, s(30)));
    }

    #[test]
    fn playable_time_inverts_locate_inside_segments() {
        let p = two_parts();
        assert_eq!(p.playable_time(1, s(15)), Some(s(75)));
        assert_eq!(p.playable_time(0, s(70)), Some(s(60)));
        assert_eq!(p.playable_time(0, s(10)), Some(s(0)));
        assert_eq!(p.playable_time(0, s(5)), None);
        assert_eq!(p.playable_time(1, s(31)), None);
        assert_eq!(p.playable_time(2, s(0)), None);
    }

    #[test]
    fn chapter_at_finds_the_current_chapter() {
        let p = two_parts();
        assert_eq!(
            [s(0), s(5), s(39), s(40), s(95)].map(|t| p.chapter_at(t)),
            [None, Some(0), Some(0), Some(1), Some(1)]
        );
    }

    #[test]
    fn a_chapter_may_start_at_zero() {
        let p = Playable::new(vec![segment(0, 10)], vec![chapter(0)], vec![]).unwrap();
        assert_eq!(p.chapter_at(s(0)), Some(0));
    }

    #[test]
    fn invalid_playables_are_rejected() {
        use PlayableError as E;
        let ok_track = || vec![track(1, 1)];
        let one = || vec![segment(0, 10)];
        assert_eq!(Playable::new(vec![], vec![], vec![]), Err(E::NoSegments));
        assert_eq!(
            Playable::new(vec![segment(0, 10), segment(5, 5)], vec![], vec![]),
            Err(E::InvalidSegment { index: 1 })
        );
        assert_eq!(
            Playable::new(vec![segment(-1, 10)], vec![], vec![]),
            Err(E::InvalidSegment { index: 0 })
        );
        let huge = Segment {
            end: ns(i64::MAX),
            ..segment(0, 1)
        };
        assert_eq!(
            Playable::new(vec![huge.clone(), huge], vec![], vec![]),
            Err(E::TooLong)
        );
        assert_eq!(
            Playable::new(one(), vec![chapter(2), chapter(2)], ok_track()),
            Err(E::ChapterOutOfOrder { index: 1 })
        );
        assert_eq!(
            Playable::new(one(), vec![chapter(10)], ok_track()),
            Err(E::ChapterOutOfRange { index: 0 })
        );
        assert_eq!(
            Playable::new(
                one(),
                vec![Chapter {
                    start: ns(-1),
                    title: None
                }],
                ok_track()
            ),
            Err(E::ChapterOutOfRange { index: 0 })
        );
        assert_eq!(
            Playable::new(one(), vec![], vec![track(1, 1), track(1, 1)]),
            Err(E::DuplicateTrack { id: TrackId(1) })
        );
        assert_eq!(
            Playable::new(one(), vec![], vec![track(2, 2)]),
            Err(E::StreamCountMismatch { id: TrackId(2) })
        );
    }

    #[test]
    fn a_track_tells_its_stream_per_segment() {
        let track = Track {
            source: TrackSource::Embedded(vec![Some(3), None, Some(5)]),
            ..track(1, 0)
        };
        assert_eq!(
            [0, 1, 2, 3].map(|segment| track.stream(segment)),
            [Some(3), None, Some(5), None]
        );
    }

    #[test]
    fn a_sidecar_track_has_no_stream() {
        assert_eq!(sidecar(1).stream(0), None);
    }

    #[test]
    fn a_sidecar_needs_one_segment() {
        let new = |segments| Playable::new(segments, vec![], vec![sidecar(4)]);
        assert_eq!(
            new(vec![segment(0, 10), segment(0, 10)]),
            Err(PlayableError::SidecarSegments { id: TrackId(4) })
        );
        assert!(new(vec![segment(0, 10)]).is_ok());
    }

    #[test]
    fn accessors_return_what_was_given() {
        let p = two_parts();
        assert_eq!(
            (p.segments().len(), p.chapters().len(), p.tracks()[0].id),
            (2, 2, TrackId(1))
        );
        assert_eq!(p.segments()[1].end, s(30));
        assert_eq!(p.chapters()[1].start, s(40));
    }

    #[test]
    fn every_error_has_a_message() {
        use PlayableError as E;
        let cases = [
            (E::NoSegments, ""),
            (E::InvalidSegment { index: 3 }, "3"),
            (E::TooLong, ""),
            (E::ChapterOutOfOrder { index: 4 }, "4"),
            (E::ChapterOutOfRange { index: 5 }, "5"),
            (E::DuplicateTrack { id: TrackId(6) }, "6"),
            (E::StreamCountMismatch { id: TrackId(7) }, "7"),
            (E::SidecarSegments { id: TrackId(8) }, "8"),
        ];
        for (error, needle) in cases {
            let message = error.to_string();
            assert!(!message.is_empty() && message.contains(needle), "{message}");
        }
    }
}
