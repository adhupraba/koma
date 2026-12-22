//! What files say about themselves, as the Playable the engine plays.

use koma_core::{
    Chapter, MediaTime, Playable, PlayableError, Segment, Track, TrackId, TrackKind, TrackSource,
    VPath,
};
use koma_ffmpeg::{MediaInfo, StreamInfo, StreamKind};
use koma_subs::sidecar::language_from_token;

/// The length of a file that claims none. Playback ends where its data ends, so this only has to be longer than any film.
const UNKNOWN_LENGTH: MediaTime = MediaTime::from_nanos(24 * 60 * 60 * 1_000_000_000);

/// A subtitle file the caller found next to the film.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sidecar {
    /// Where the file is.
    pub path: VPath,
    /// Its language as found: a tag such as `en`, or a code or English name a file name gave.
    pub language: Option<String>,
    /// What to call the track.
    pub title: Option<String>,
    /// It shows only what a viewer of the film's own language needs.
    pub forced: bool,
    /// It is made for people who are deaf or hard of hearing.
    pub hearing_impaired: bool,
}

/// The Playable of one film: its files, one after another, each whole. The first file gives the tracks, and the n-th track of a
/// kind in a later file continues the n-th of the first. The sidecars follow as subtitle tracks. Languages become BCP 47 tags.
///
/// # Errors
/// [`PlayableError`] when there is no file, when a film of several files has a sidecar, or when the times a file claims do not
/// fit in a [`MediaTime`].
pub fn playable(
    parts: &[(VPath, MediaInfo)],
    sidecars: &[Sidecar],
) -> Result<Playable, PlayableError> {
    let mut segments = Vec::with_capacity(parts.len());
    let mut chapters = Vec::new();
    let mut offset = MediaTime::ZERO;
    for (location, info) in parts {
        let (start, end) = (
            first(info),
            plus(first(info), length(info).unwrap_or(UNKNOWN_LENGTH)),
        );
        // Files may list them in any order and twice.
        let mut listed: Vec<_> = info.chapters.iter().collect();
        listed.sort_by_key(|chapter| chapter.start);
        listed.dedup_by_key(|chapter| chapter.start);
        // Pictures often start a little after zero, and the first chapter starts at zero. Of several before the start, the last one is playing there.
        let begun = listed.partition_point(|chapter| chapter.start <= start);
        for chapter in listed.into_iter().skip(begun.saturating_sub(1)) {
            let at = chapter.start.max(start);
            if at < end {
                chapters.push(Chapter {
                    start: plus(offset, minus(at, start)),
                    title: chapter.title.clone(),
                });
            }
        }
        offset = plus(offset, minus(end, start));
        segments.push(Segment {
            location: location.clone(),
            start,
            end,
        });
    }
    let mut tracks = tracks(parts);
    add_sidecars(&mut tracks, sidecars);
    Playable::new(segments, chapters, tracks)
}

/// Whether a segment of this file that ends at `end` covers all that the file claims to hold. Such a segment plays to the end of the data,
/// because the claim can be wrong.
pub(crate) fn runs_to_end(info: &MediaInfo, end: MediaTime) -> bool {
    length(info).is_none_or(|length| end >= plus(first(info), length))
}

/// Where the file starts. Sound can start a moment before zero, which is only the decoder's run-up.
fn first(info: &MediaInfo) -> MediaTime {
    info.start_time.unwrap_or_default().max(MediaTime::ZERO)
}

/// The length the file claims.
fn length(info: &MediaInfo) -> Option<MediaTime> {
    let longest = || {
        info.streams
            .iter()
            .filter_map(|stream| stream.duration)
            .max()
    };
    info.duration.or_else(longest)
}

fn tracks(parts: &[(VPath, MediaInfo)]) -> Vec<Track> {
    let Some((_, first)) = parts.first() else {
        return Vec::new();
    };
    let playing = first
        .streams
        .iter()
        .filter_map(|stream| Some((stream, track_kind(stream)?)));
    let mut tracks: Vec<Track> = Vec::new();
    for (id, (stream, kind)) in (0..).zip(playing) {
        let nth = tracks.iter().filter(|track| track.kind == kind).count();
        tracks.push(Track {
            id: TrackId(id),
            kind,
            language: stream.language.as_deref().and_then(bcp_47),
            title: stream.title.clone(),
            default: stream.disposition.default,
            forced: stream.disposition.forced,
            hearing_impaired: stream.disposition.hearing_impaired,
            source: TrackSource::Embedded(
                parts
                    .iter()
                    .map(|(_, info)| nth_stream(info, kind, nth))
                    .collect(),
            ),
        });
    }
    tracks
}

/// Lists the sidecars after the tracks so far, with the next ids.
fn add_sidecars(tracks: &mut Vec<Track>, sidecars: &[Sidecar]) {
    for (id, sidecar) in (0..).skip(tracks.len()).zip(sidecars) {
        tracks.push(Track {
            id: TrackId(id),
            kind: TrackKind::Subtitle,
            language: sidecar.language.as_deref().and_then(bcp_47),
            title: sidecar.title.clone(),
            default: false,
            forced: sidecar.forced,
            hearing_impaired: sidecar.hearing_impaired,
            source: TrackSource::Sidecar(sidecar.path.clone()),
        });
    }
}

/// The BCP 47 tag of a language as a container or a file name gives it, or `None` when it names none. The whole string,
/// or else its part before the first `-`, can be a code or an English name. A tag that is not known is kept, in lower
/// case.
fn bcp_47(found: &str) -> Option<String> {
    let found = found.trim_end_matches('-');
    if let Some(code) = language_from_token(found) {
        return Some(code.to_owned());
    }
    let (primary, rest) = found.split_at(found.find('-').unwrap_or(found.len()));
    if primary.is_empty() || primary.eq_ignore_ascii_case("und") {
        return None;
    }
    Some(match language_from_token(primary) {
        Some(code) => format!("{code}{rest}"),
        None => found.to_lowercase(),
    })
}

/// The index of the file's `nth` stream of a kind.
fn nth_stream(info: &MediaInfo, kind: TrackKind, nth: usize) -> Option<u32> {
    let mut streams = info
        .streams
        .iter()
        .filter(|stream| track_kind(stream) == Some(kind));
    streams
        .nth(nth)
        .and_then(|stream| u32::try_from(stream.index).ok())
}

/// The kind of track a stream gives. An attached picture is artwork, not a track.
fn track_kind(stream: &StreamInfo) -> Option<TrackKind> {
    match stream.kind {
        StreamKind::Video(_) if !stream.disposition.attached_pic => Some(TrackKind::Video),
        StreamKind::Audio(_) => Some(TrackKind::Audio),
        StreamKind::Subtitle => Some(TrackKind::Subtitle),
        // Cover art, attachments, data and whatever `koma-ffmpeg` adds later are not tracks.
        _ => None,
    }
}

/// `a + b`, at most the last `MediaTime`: a file can claim any time. [`Playable::new`] refuses what is too long.
fn plus(a: MediaTime, b: MediaTime) -> MediaTime {
    MediaTime::from_nanos(a.as_nanos().saturating_add(b.as_nanos()))
}

/// `a − b`, for times that are not negative.
fn minus(a: MediaTime, b: MediaTime) -> MediaTime {
    MediaTime::from_nanos(a.as_nanos().saturating_sub(b.as_nanos()))
}

#[cfg(test)]
mod tests {
    use koma_core::{TrackId, TrackKind};
    use koma_ffmpeg::{AudioInfo, ChapterInfo, Disposition, StreamInfo, StreamKind};

    use super::*;
    use crate::test_media::{H264_AAC_MP4, H264_AAC_TS, HEVC10_FEATURES_MKV, info, path};

    const DAY: i64 = 24 * 60 * 60 * 1_000;

    fn ms(millis: i64) -> MediaTime {
        MediaTime::from_millis(millis).unwrap()
    }

    /// A file that claims a start and a duration in milliseconds.
    fn file(start: Option<i64>, duration: Option<i64>) -> MediaInfo {
        MediaInfo {
            start_time: start.map(ms),
            duration: duration.map(ms),
            chapters: vec![],
            streams: vec![],
        }
    }

    fn audio() -> StreamKind {
        StreamKind::Audio(AudioInfo {
            sample_rate: None,
            channel_count: 2,
            channel_positions: vec![],
        })
    }

    /// A file of one second with streams of these kinds.
    fn with_streams(kinds: Vec<StreamKind>) -> MediaInfo {
        let streams = kinds.into_iter().enumerate();
        let streams = streams.map(|(index, kind)| StreamInfo {
            index,
            kind,
            codec: String::new(),
            time_base: None,
            start_time: None,
            duration: None,
            language: None,
            title: None,
            disposition: Disposition::default(),
        });
        MediaInfo {
            streams: streams.collect(),
            ..file(None, Some(1_000))
        }
    }

    /// A file with chapters that start at `starts`, each named after its start.
    fn with_chapters(start: i64, duration: i64, starts: &[i64]) -> MediaInfo {
        let chapters = starts.iter().map(|start| ChapterInfo {
            start: ms(*start),
            title: Some(start.to_string()),
        });
        MediaInfo {
            chapters: chapters.collect(),
            ..file(Some(start), Some(duration))
        }
    }

    fn embedded(streams: &[Option<u32>]) -> TrackSource {
        TrackSource::Embedded(streams.to_vec())
    }

    fn one(info: MediaInfo) -> Playable {
        playable(&[(path("a.mkv"), info)], &[]).unwrap()
    }

    fn range(info: MediaInfo) -> (MediaTime, MediaTime) {
        let playable = one(info);
        (playable.segments()[0].start, playable.segments()[0].end)
    }

    /// The chapters' starts in milliseconds and their titles.
    fn chapters(playable: &Playable) -> Vec<(i64, &str)> {
        let chapters = playable.chapters().iter();
        chapters
            .map(|c| (c.start.as_millis(), c.title.as_deref().unwrap()))
            .collect()
    }

    #[test]
    fn a_segment_covers_what_the_file_claims() {
        assert_eq!(
            range(file(Some(1_400), Some(2_000))),
            (ms(1_400), ms(3_400))
        );
        assert_eq!(range(file(None, Some(2_000))), (ms(0), ms(2_000)));
        assert_eq!(range(file(Some(-21), Some(2_000))), (ms(0), ms(2_000)));
    }

    #[test]
    fn the_longest_stream_counts_without_a_duration() {
        let mut info = with_streams(vec![audio(), audio(), audio()]);
        info.duration = None;
        info.start_time = Some(ms(500));
        info.streams[0].duration = Some(ms(2_000));
        info.streams[1].duration = Some(ms(3_000));
        assert_eq!(range(info), (ms(500), ms(3_500)));
    }

    #[test]
    fn a_file_of_unknown_length_gets_a_day() {
        assert_eq!(range(file(Some(500), None)), (ms(500), ms(500 + DAY)));
    }

    #[test]
    fn times_at_the_edge_do_not_overflow() {
        let mut info = file(Some(1_000), None);
        info.duration = Some(MediaTime::from_nanos(i64::MAX));
        assert_eq!(range(info.clone()).1.as_nanos(), i64::MAX);
        info.chapters = with_chapters(0, 1, &[5_000]).chapters;
        let parts = [(path("a.mkv"), info.clone()), (path("b.mkv"), info.clone())];
        assert_eq!(playable(&parts, &[]), Err(PlayableError::TooLong));
        info.start_time = info.duration;
        let invalid = Err(PlayableError::InvalidSegment { index: 0 });
        assert_eq!(playable(&[(path("a.mkv"), info)], &[]), invalid);
    }

    #[test]
    fn nothing_is_not_playable() {
        assert_eq!(playable(&[], &[]), Err(PlayableError::NoSegments));
    }

    #[test]
    fn video_audio_and_subtitles_give_tracks() {
        let mut info = with_streams(vec![
            StreamKind::Other,
            audio(),
            StreamKind::Subtitle,
            audio(),
        ]);
        info.streams[1].language = Some("eng".to_owned());
        info.streams[2].title = Some("Signs".to_owned());
        info.streams[2].disposition.forced = true;
        info.streams[2].disposition.hearing_impaired = true;
        info.streams[3].disposition.default = true;
        let playable = one(info);
        let tracks = playable.tracks();
        let kinds: Vec<_> = tracks
            .iter()
            .map(|t| (t.id, t.kind, t.source.clone()))
            .collect();
        assert_eq!(
            kinds,
            [
                (TrackId(0), TrackKind::Audio, embedded(&[Some(1)])),
                (TrackId(1), TrackKind::Subtitle, embedded(&[Some(2)])),
                (TrackId(2), TrackKind::Audio, embedded(&[Some(3)])),
            ]
        );
        assert_eq!(tracks[0].language.as_deref(), Some("en"));
        assert_eq!(tracks[1].title.as_deref(), Some("Signs"));
        assert_eq!(
            tracks
                .iter()
                .map(|t| (t.forced, t.default))
                .collect::<Vec<_>>(),
            [(false, false), (true, false), (false, true)]
        );
        assert_eq!(
            tracks
                .iter()
                .map(|t| t.hearing_impaired)
                .collect::<Vec<_>>(),
            [false, true, false]
        );
    }

    #[test]
    fn later_parts_match_by_kind_and_order() {
        let first = with_streams(vec![audio(), StreamKind::Subtitle, audio(), audio()]);
        let second = with_streams(vec![
            StreamKind::Subtitle,
            StreamKind::Other,
            audio(),
            audio(),
        ]);
        let parts = [(path("a.mkv"), first), (path("b.mkv"), second)];
        let playable = playable(&parts, &[]).unwrap();
        let streams: Vec<_> = playable.tracks().iter().map(|t| t.source.clone()).collect();
        assert_eq!(
            streams,
            [
                embedded(&[Some(0), Some(2)]),
                embedded(&[Some(1), Some(0)]),
                embedded(&[Some(2), Some(3)]),
                embedded(&[Some(3), None]),
            ]
        );
        assert_eq!(playable.segments()[1].location, path("b.mkv"));
    }

    fn sidecar(name: &str, language: Option<&str>) -> Sidecar {
        Sidecar {
            path: path(name),
            language: language.map(str::to_owned),
            title: None,
            forced: false,
            hearing_impaired: false,
        }
    }

    #[test]
    fn sidecars_follow_the_embedded_tracks() {
        let info = with_streams(vec![audio(), StreamKind::Subtitle]);
        let sidecars = [
            Sidecar {
                title: Some("Signs".to_owned()),
                forced: true,
                ..sidecar("a.en.srt", Some("en"))
            },
            Sidecar {
                hearing_impaired: true,
                ..sidecar("a.ass", None)
            },
        ];
        let playable = playable(&[(path("a.mkv"), info)], &sidecars).unwrap();
        let tracks = playable.tracks();
        assert_eq!(tracks.len(), 4);
        let track = |id, title: Option<&str>, language: Option<&str>, name| Track {
            id: TrackId(id),
            kind: TrackKind::Subtitle,
            language: language.map(str::to_owned),
            title: title.map(str::to_owned),
            default: false,
            forced: false,
            hearing_impaired: false,
            source: TrackSource::Sidecar(path(name)),
        };
        assert_eq!(
            tracks[2..],
            [
                Track {
                    forced: true,
                    ..track(2, Some("Signs"), Some("en"), "a.en.srt")
                },
                Track {
                    hearing_impaired: true,
                    ..track(3, None, None, "a.ass")
                },
            ]
        );
    }

    #[test]
    fn a_sidecar_for_two_parts_is_refused() {
        let info = with_streams(vec![audio()]);
        let parts = [(path("a.mkv"), info.clone()), (path("b.mkv"), info)];
        assert_eq!(
            playable(&parts, &[sidecar("a.srt", None)]),
            Err(PlayableError::SidecarSegments { id: TrackId(1) })
        );
    }

    #[test]
    fn languages_become_bcp_47() {
        for (found, tag) in [
            ("eng", Some("en")),
            ("jpn", Some("ja")),
            ("fre", Some("fr")),
            ("ger-CH", Some("de-CH")),
            ("English", Some("en")),
            ("pt-BR", Some("pt-BR")),
            ("und", None),
            ("UND", None),
            ("und-US", None),
            ("Und-Latn-US", None),
            ("Luba-Katanga", Some("lu")),
            ("ger-", Some("de")),
            ("xyz-", Some("xyz")),
            ("-", None),
            ("", None),
            ("FIL", Some("fil")),
            ("FIL-PH", Some("fil-ph")),
        ] {
            let mut info = with_streams(vec![StreamKind::Subtitle]);
            info.streams[0].language = Some(found.to_owned());
            let parts = [(path("a.mkv"), info)];
            let playable = playable(&parts, &[sidecar("a.srt", Some(found))]).unwrap();
            let languages: Vec<_> = playable
                .tracks()
                .iter()
                .map(|t| t.language.as_deref())
                .collect();
            assert_eq!(languages, [tag, tag], "{found}");
        }
    }

    #[test]
    fn chapters_move_into_playable_time() {
        let parts = [
            (path("a.mkv"), with_chapters(1_000, 5_000, &[1_500, 4_000])),
            (path("b.mkv"), with_chapters(2_000, 3_000, &[2_000, 4_999])),
        ];
        let playable = playable(&parts, &[]).unwrap();
        assert_eq!(
            chapters(&playable),
            [
                (500, "1500"),
                (3_000, "4000"),
                (5_000, "2000"),
                (7_999, "4999")
            ]
        );
    }

    #[test]
    fn a_chapter_before_the_first_picture_starts_with_it() {
        let info = with_chapters(1_000, 5_000, &[0, 2_000]);
        assert_eq!(chapters(&one(info)), [(0, "0"), (1_000, "2000")]);
    }

    #[test]
    fn of_the_chapters_before_the_start_the_last_one_counts() {
        let info = with_chapters(600_000, 900_000, &[300_000, 590_000, 0, 900_000]);
        assert_eq!(chapters(&one(info)), [(0, "590000"), (300_000, "900000")]);
    }

    #[test]
    fn chapters_are_sorted_and_those_past_the_end_left_out() {
        let info = with_chapters(0, 5_000, &[3_000, 0, 5_000, 4_999, 3_000]);
        let playable = one(info);
        assert_eq!(
            chapters(&playable),
            [(0, "0"), (3_000, "3000"), (4_999, "4999")]
        );
    }

    #[test]
    fn the_clips_give_their_tracks() {
        use TrackKind::{Audio, Subtitle, Video};
        let tracks = |clip| {
            let playable = one(info(clip));
            let tracks = playable.tracks().iter();
            tracks.map(|t| (t.kind, t.stream(0))).collect::<Vec<_>>()
        };
        let pair = [(Video, Some(0)), (Audio, Some(1))];
        assert_eq!(tracks(H264_AAC_MP4), pair);
        assert_eq!(tracks(H264_AAC_TS), pair);
        // The fifth stream is an attached picture.
        assert_eq!(
            tracks(HEVC10_FEATURES_MKV),
            [
                (Video, Some(0)),
                (Audio, Some(1)),
                (Audio, Some(2)),
                (Subtitle, Some(3))
            ]
        );
        let ts = range(info(H264_AAC_TS));
        assert_eq!((ts.0.as_millis(), ts.1.as_millis()), (1_458, 3_480));
        let mkv = one(info(HEVC10_FEATURES_MKV));
        assert_eq!(chapters(&mkv), [(0, "Opening"), (1_000, "Ending")]);
    }

    #[test]
    fn a_segment_runs_to_the_end_the_file_claims() {
        let part = file(Some(1_000), Some(5_000));
        assert!(!runs_to_end(&part, ms(5_999)));
        assert!(runs_to_end(&part, ms(6_000)));
        assert!(runs_to_end(&part, ms(6_001)));
        assert!(runs_to_end(&file(None, None), ms(1)));
        for clip in [H264_AAC_MP4, H264_AAC_TS, HEVC10_FEATURES_MKV] {
            let claimed = info(clip);
            let end = range(claimed.clone()).1;
            assert!(runs_to_end(&claimed, end));
        }
    }
}
