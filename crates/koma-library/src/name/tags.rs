//! The words that describe a release rather than name it.

use super::token::Token;
use super::{AudioCodec, Edition, Source, Tags, VideoCodec};

/// What a tag says.
#[derive(Clone, Copy, Debug)]
enum Tag {
    Resolution(u16),
    Source(Source),
    Video(VideoCodec),
    BitDepth(u8),
    Audio(AudioCodec),
    Edition(Edition),
    /// Known, but not reported.
    Other,
}

type Row = (&'static [&'static str], Tag);

/// Tags that end a title wherever they stand.
const STRONG: &[Row] = &[
    (&["480p"], Tag::Resolution(480)),
    (&["480i"], Tag::Resolution(480)),
    (&["576p"], Tag::Resolution(576)),
    (&["576i"], Tag::Resolution(576)),
    (&["720p"], Tag::Resolution(720)),
    (&["1280x720"], Tag::Resolution(720)),
    (&["1080p"], Tag::Resolution(1080)),
    (&["1080i"], Tag::Resolution(1080)),
    (&["1920x1080"], Tag::Resolution(1080)),
    (&["1440p"], Tag::Resolution(1440)),
    (&["2160p"], Tag::Resolution(2160)),
    (&["3840x2160"], Tag::Resolution(2160)),
    (&["4320p"], Tag::Resolution(4320)),
    (&["bluray"], Tag::Source(Source::BluRay)),
    (&["blu", "ray"], Tag::Source(Source::BluRay)),
    (&["bdrip"], Tag::Source(Source::BluRay)),
    (&["brrip"], Tag::Source(Source::BluRay)),
    (&["bdremux"], Tag::Source(Source::BluRay)),
    (&["web", "dl"], Tag::Source(Source::Web)),
    (&["webdl"], Tag::Source(Source::Web)),
    (&["webrip"], Tag::Source(Source::WebRip)),
    (&["web", "rip"], Tag::Source(Source::WebRip)),
    (&["hdtv"], Tag::Source(Source::Tv)),
    (&["pdtv"], Tag::Source(Source::Tv)),
    (&["dvdrip"], Tag::Source(Source::Dvd)),
    (&["dvd", "rip"], Tag::Source(Source::Dvd)),
    (&["x264"], Tag::Video(VideoCodec::H264)),
    (&["h264"], Tag::Video(VideoCodec::H264)),
    (&["h", "264"], Tag::Video(VideoCodec::H264)),
    (&["avc"], Tag::Video(VideoCodec::H264)),
    (&["x265"], Tag::Video(VideoCodec::Hevc)),
    (&["h265"], Tag::Video(VideoCodec::Hevc)),
    (&["h", "265"], Tag::Video(VideoCodec::Hevc)),
    (&["hevc"], Tag::Video(VideoCodec::Hevc)),
    (&["av1"], Tag::Video(VideoCodec::Av1)),
    (&["vp9"], Tag::Video(VideoCodec::Vp9)),
    (&["vc1"], Tag::Video(VideoCodec::Vc1)),
    (&["vc", "1"], Tag::Video(VideoCodec::Vc1)),
    (&["mpeg2"], Tag::Video(VideoCodec::Mpeg2)),
    (&["mpeg", "2"], Tag::Video(VideoCodec::Mpeg2)),
    (&["xvid"], Tag::Video(VideoCodec::Mpeg4)),
    (&["divx"], Tag::Video(VideoCodec::Mpeg4)),
    (&["8bit"], Tag::BitDepth(8)),
    (&["8", "bit"], Tag::BitDepth(8)),
    (&["10bit"], Tag::BitDepth(10)),
    (&["10bits"], Tag::BitDepth(10)),
    (&["10", "bit"], Tag::BitDepth(10)),
    (&["10", "bits"], Tag::BitDepth(10)),
    (&["hi10p"], Tag::BitDepth(10)),
    (&["12bit"], Tag::BitDepth(12)),
    (&["aac"], Tag::Audio(AudioCodec::Aac)),
    (&["ac3"], Tag::Audio(AudioCodec::Ac3)),
    (&["ac", "3"], Tag::Audio(AudioCodec::Ac3)),
    (&["eac3"], Tag::Audio(AudioCodec::Eac3)),
    (&["e", "ac", "3"], Tag::Audio(AudioCodec::Eac3)),
    (&["e", "ac3"], Tag::Audio(AudioCodec::Eac3)),
    (&["ddp"], Tag::Audio(AudioCodec::Eac3)),
    (&["dd+"], Tag::Audio(AudioCodec::Eac3)),
    (&["truehd"], Tag::Audio(AudioCodec::TrueHd)),
    (&["dts"], Tag::Audio(AudioCodec::Dts)),
    (&["dts", "hd"], Tag::Audio(AudioCodec::DtsHd)),
    (&["dts", "hd", "ma"], Tag::Audio(AudioCodec::DtsHd)),
    (&["dtshd"], Tag::Audio(AudioCodec::DtsHd)),
    (&["dts", "x"], Tag::Audio(AudioCodec::DtsHd)),
    (&["flac"], Tag::Audio(AudioCodec::Flac)),
    (&["lpcm"], Tag::Audio(AudioCodec::Pcm)),
];

/// Tags that could also be words of a title.
const WEAK: &[Row] = &[
    (&["4k"], Tag::Resolution(2160)),
    (&["uhd"], Tag::Resolution(2160)),
    (&["bd"], Tag::Source(Source::BluRay)),
    (&["web"], Tag::Source(Source::Web)),
    (&["dvd"], Tag::Source(Source::Dvd)),
    (&["dd"], Tag::Audio(AudioCodec::Ac3)),
    (&["opus"], Tag::Audio(AudioCodec::Opus)),
    (&["mp3"], Tag::Audio(AudioCodec::Mp3)),
    (&["pcm"], Tag::Audio(AudioCodec::Pcm)),
    (&["extended"], Tag::Edition(Edition::Extended)),
    (&["extended", "cut"], Tag::Edition(Edition::Extended)),
    (&["extended", "edition"], Tag::Edition(Edition::Extended)),
    (&["director's", "cut"], Tag::Edition(Edition::DirectorsCut)),
    (&["director’s", "cut"], Tag::Edition(Edition::DirectorsCut)),
    (&["directors", "cut"], Tag::Edition(Edition::DirectorsCut)),
    (&["theatrical"], Tag::Edition(Edition::Theatrical)),
    (&["theatrical", "cut"], Tag::Edition(Edition::Theatrical)),
    (&["final", "cut"], Tag::Edition(Edition::FinalCut)),
    (&["uncut"], Tag::Edition(Edition::Uncut)),
    (&["unrated"], Tag::Edition(Edition::Unrated)),
    (&["remastered"], Tag::Edition(Edition::Remastered)),
    (&["remaster"], Tag::Edition(Edition::Remastered)),
    (&["imax"], Tag::Edition(Edition::Imax)),
    (&["special", "edition"], Tag::Edition(Edition::Special)),
    (&["ultimate", "edition"], Tag::Edition(Edition::Ultimate)),
    (&["repack"], Tag::Other),
    (&["proper"], Tag::Other),
    (&["internal"], Tag::Other),
    (&["limited"], Tag::Other),
    (&["complete"], Tag::Other),
    (&["remux"], Tag::Other),
    (&["hdr"], Tag::Other),
    (&["hdr10"], Tag::Other),
    (&["hdr10+"], Tag::Other),
    (&["dv"], Tag::Other),
    (&["dovi"], Tag::Other),
    (&["dolby", "vision"], Tag::Other),
    (&["hlg"], Tag::Other),
    (&["sdr"], Tag::Other),
    (&["atmos"], Tag::Other),
    (&["dual", "audio"], Tag::Other),
    (&["multi"], Tag::Other),
    (&["subbed"], Tag::Other),
    (&["dubbed"], Tag::Other),
    (&["tmdb"], Tag::Other),
    (&["tmdbid"], Tag::Other),
    (&["imdb"], Tag::Other),
    (&["imdbid"], Tag::Other),
    (&["tvdb"], Tag::Other),
    (&["tvdbid"], Tag::Other),
    (&["2.0"], Tag::Other),
    (&["5.1"], Tag::Other),
    (&["7.1"], Tag::Other),
];

/// Channel layouts written onto the name of an audio codec.
const CHANNELS: &[&str] = &["2.0", "5.1", "7.1"];

/// A tag found in a name.
#[derive(Clone, Copy, Debug)]
pub(super) struct Found {
    tag: Tag,
    /// How many words it takes, at least one.
    pub(super) words: usize,
    /// Whether it ends a title wherever it stands.
    pub(super) strong: bool,
}

impl Found {
    /// Whether it says that the film was restored, which the year next to it then belongs to.
    pub(super) fn is_remaster(self) -> bool {
        matches!(self.tag, Tag::Edition(Edition::Remastered))
    }
}

/// The longest tag that starts with the first of `tokens`.
pub(super) fn tag_at(tokens: &[Token<'_>]) -> Option<Found> {
    let find = |rows: &'static [Row], strong| {
        rows.iter()
            .filter(|(words, _)| starts_with(tokens, words))
            .map(move |&(words, tag)| Found {
                tag,
                words: words.len(),
                strong,
            })
    };
    find(STRONG, true)
        .chain(find(WEAK, false))
        .max_by_key(|found| found.words)
}

/// Whether `tokens` starts with `words`, all in the same bracket or all outside.
fn starts_with(tokens: &[Token<'_>], words: &[&str]) -> bool {
    tokens.get(..words.len()).is_some_and(|tokens| {
        tokens.iter().zip(words).all(|(token, word)| {
            token.bracket == tokens[0].bracket
                && (token.text.eq_ignore_ascii_case(word)
                    || without_channels(token.text).eq_ignore_ascii_case(word))
        })
    })
}

/// `AAC` for `AAC5.1`.
fn without_channels(text: &str) -> &str {
    CHANNELS
        .iter()
        .find_map(|channels| text.strip_suffix(channels))
        .unwrap_or(text)
}

impl Tags {
    /// Notes what `found` says, unless an earlier tag said something about the same.
    pub(super) fn add(&mut self, found: Found) {
        match found.tag {
            Tag::Resolution(height) => {
                self.resolution.get_or_insert(height);
            }
            Tag::Source(source) => {
                self.source.get_or_insert(source);
            }
            Tag::Video(codec) => {
                self.video.get_or_insert(codec);
            }
            Tag::BitDepth(bits) => {
                self.bit_depth.get_or_insert(bits);
            }
            Tag::Audio(codec) => {
                self.audio.get_or_insert(codec);
            }
            Tag::Edition(edition) => {
                self.edition.get_or_insert(edition);
            }
            Tag::Other => {}
        }
    }
}
