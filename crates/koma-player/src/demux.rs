//! The demux thread: opens the files of a [`Playable`], goes where a [`Go`] says, and fills the packet queues.

mod file;
mod reading;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::mem;
use std::sync::Arc;
use std::time::Duration;

use koma_core::{
    Interrupt, MediaTime, Playable, RandomAccess, SourceError, TrackId, TrackKind, VPath,
};
use koma_ffmpeg::{AudioDecoder, FfmpegError, HardwareDevice, Packet, StreamKind, VideoDecoder};

use self::file::{File, Streams};
use self::reading::{Reading, Sink, Span, video_sample_aspect};
use crate::core::{Go, Input, Level, Then};
use crate::decode::playback_error;
use crate::packets::{Item, PacketQueue};
use crate::resolve::runs_to_end;
use crate::subtitles::{FONT_LIMIT, SubtitleSource, SubtitleStore, VideoGeometry, fonts};
use crate::worker::{Step, Worker};

/// Opens a file. Its reads must end soon after the [`Interrupt`] is triggered. One that does not keeps a thread until it returns.
pub type Opener =
    Arc<dyn Fn(&VPath, Interrupt) -> Result<Box<dyn RandomAccess>, SourceError> + Send + Sync>;

/// How long the thread sleeps without work. Commands and free room wake it.
const REST: Duration = Duration::from_hours(1);

/// A part whose data ends this much too early does not lead into the next one, which would otherwise start too soon.
const EARLY: i64 = 2_000_000_000;

/// A [`Go`] and the queues to fill for it.
#[derive(Clone)]
pub(crate) struct Feed {
    pub(crate) go: Go,
    pub(crate) video: Arc<PacketQueue<VideoDecoder>>,
    pub(crate) audio: Arc<PacketQueue<AudioDecoder>>,
}

/// How much may wait in the queues.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// A queue with this many bytes is full.
    pub(crate) bytes: usize,
    /// A queue of this length is full too.
    pub(crate) length: Duration,
    /// While the other queue is empty, a full one grows up to this many bytes, because a file can hold sound and picture far apart.
    pub(crate) most: usize,
}

impl Limits {
    pub(crate) const NORMAL: Self = Self {
        // 16 MiB.
        bytes: 16_777_216,
        length: Duration::from_secs(10),
        // 128 MiB.
        most: 134_217_728,
    };
}

/// The demux thread's work.
pub(crate) struct DemuxWorker {
    playable: Arc<Playable>,
    /// Takes the subtitles, fonts and geometry of the film.
    store: Arc<SubtitleStore>,
    opener: Opener,
    interrupt: Interrupt,
    limits: Limits,
    hardware: Option<HardwareDevice>,
    tell: Box<dyn Fn(Input) + Send>,
    /// The file used last, for the next [`Go`].
    file: Option<File>,
    /// The thread has answered its first command, which takes until the file is open. From then on it answers at once.
    has_answered: bool,
    work: Work,
}

enum Work {
    Nothing,
    Go(Feed),
    Read(Box<Reading>),
}

impl Worker for DemuxWorker {
    type Command = Feed;

    fn command(&mut self, feed: Feed) {
        let epoch = feed.go.epoch;
        if self.has_answered {
            (self.tell)(Input::Taken { epoch });
        }
        if let Work::Read(reading) = mem::replace(&mut self.work, Work::Go(feed)) {
            self.file = Some(reading.file);
        }
    }

    fn step(&mut self) -> Step {
        match mem::replace(&mut self.work, Work::Nothing) {
            Work::Nothing => return Step::Wait(REST),
            Work::Go(feed) => self.go(feed),
            Work::Read(mut reading) => {
                if reading.must_wait(self.limits, &self.tell) {
                    self.work = Work::Read(reading);
                    return Step::Wait(REST);
                }
                self.read(reading);
            }
        }
        Step::Busy
    }
}

impl DemuxWorker {
    pub(crate) fn new(
        playable: Arc<Playable>,
        opener: Opener,
        interrupt: Interrupt,
        limits: Limits,
        hardware: Option<HardwareDevice>,
        store: Arc<SubtitleStore>,
        tell: impl Fn(Input) + Send + 'static,
    ) -> Self {
        Self {
            playable,
            store,
            opener,
            interrupt,
            limits,
            hardware,
            tell: Box::new(tell),
            file: None,
            has_answered: false,
            work: Work::Nothing,
        }
    }

    /// Opens the file and finds the place. On an interrupt nothing more happens, because a newer command waits.
    fn go(&mut self, feed: Feed) {
        let go = feed.go;
        // The store lets go of what is farthest from here, so it has to know before the packets from here arrive.
        self.store.set_playhead(go.epoch, go.to);
        match self.place(&go) {
            Ok((file, streams, held)) => {
                let span = self.span(&file);
                let (hardware, sink) = (self.hardware.as_ref(), self.sink());
                let (mut reading, broken) =
                    Reading::new(feed, file, streams, span, held, hardware, sink);
                for (lane, error) in broken {
                    let level = Level::Broken(playback_error(error));
                    let epoch = go.epoch;
                    (self.tell)(Input::Level { epoch, lane, level });
                }
                if go.exact {
                    reading.begin();
                    self.work = Work::Read(Box::new(reading));
                } else {
                    self.file = Some(reading.show());
                }
            }
            Err(FfmpegError::Interrupted) => {}
            Err(error) => {
                let until = go.to;
                feed.video.push_item(Item::End { until });
                feed.audio.push_item(Item::End { until });
                (self.tell)(Input::Read {
                    epoch: go.epoch,
                    until,
                    then: Then::Fail(playback_error(error)),
                });
            }
        }
    }

    /// The file at the place of `go`, its streams, and the packets read on the way.
    fn place(&mut self, go: &Go) -> Result<(File, Streams, VecDeque<Packet>), FfmpegError> {
        let at = self.playable.locate(go.to);
        // The film can be longer than its files claim.
        let past = go
            .to
            .as_nanos()
            .saturating_sub(self.playable.duration().as_nanos());
        let target = at.file_time.as_nanos().saturating_add(past.max(0));
        let old = self.file.take().filter(|file| file.segment == at.segment);
        let opened = old.map_or_else(|| self.open(at.segment), Ok);
        if !matches!(opened, Err(FfmpegError::Interrupted))
            && !mem::replace(&mut self.has_answered, true)
        {
            let epoch = go.epoch;
            (self.tell)(Input::Taken { epoch });
        }
        let mut file = opened?;
        let streams = self.streams(go, at.segment);
        self.describe_video(&file, streams);
        let target = MediaTime::from_nanos(target);
        let mut held = file.place(target, streams, go.exact);
        if !matches!(
            held,
            Ok(_) | Err(FfmpegError::Source(_) | FfmpegError::Interrupted)
        ) {
            // Some damaged files can be read, but FFmpeg cannot seek in them.
            file = self.open(at.segment)?;
            held = file.read_to(target, streams, go.exact);
        }
        match held {
            Ok(held) => Ok((file, streams, held)),
            Err(error) => {
                // After anything but an interrupt the next command opens the file anew.
                self.file = Some(file).filter(|_| error == FfmpegError::Interrupted);
                Err(error)
            }
        }
    }

    /// Reads a packet, or goes over to what follows the last one.
    fn read(&mut self, mut reading: Box<Reading>) {
        // Nothing is read once every stream is over.
        let read = if reading.is_over() {
            Ok(false)
        } else {
            reading.read()
        };
        match read {
            Ok(true) => self.work = Work::Read(reading),
            Ok(false) => self.follow(*reading),
            Err(FfmpegError::Interrupted) => self.file = Some(reading.file),
            // The next command opens the file anew.
            Err(error) => drop(reading.finish(Then::Fail(playback_error(error)), &self.tell)),
        }
    }

    /// Goes on with the next part without a break, or ends the queues.
    fn follow(&mut self, reading: Reading) {
        let segment = reading.file.segment + 1;
        let Some(start) = self.playable.segment_start(segment) else {
            self.file = Some(reading.finish(Then::Finish, &self.tell));
            return;
        };
        let missing = start.as_nanos().saturating_sub(reading.until().as_nanos());
        if missing <= EARLY && reading.is_complete() {
            let mut feed = reading.feed.clone();
            feed.go.to = start;
            if let Ok((file, streams, held)) = self.place(&feed.go) {
                let span = self.span(&file);
                let (hardware, sink) = (self.hardware.as_ref(), self.sink());
                let (mut next, _) = Reading::new(feed, file, streams, span, held, hardware, sink);
                if next.is_complete() {
                    next.begin();
                    self.work = Work::Read(Box::new(next));
                    return;
                }
            }
        }
        // What is wrong with the next part shows when playback has come that far.
        self.file = Some(reading.finish(Then::Continue(start), &self.tell));
    }

    fn open(&self, segment: usize) -> Result<File, FfmpegError> {
        let location = &self.playable.segments()[segment].location;
        (self.opener)(location, self.interrupt.clone())
            .map_err(source_error)
            .and_then(|source| File::open(segment, source, self.interrupt.clone()))
            .inspect(|file| self.describe(file))
    }

    /// Tells the store what the file brings for subtitles: its fonts, and how each track is decoded. The first time counts.
    fn describe(&self, file: &File) {
        // Both are costly, and the store keeps only what comes first.
        if !self.store.has_fonts() {
            self.store
                .set_fonts(fonts(file.demuxer.attachments(), FONT_LIMIT));
        }
        for track in self.playable.tracks() {
            let stream = track.stream(file.segment).map(usize::try_from);
            if let (TrackKind::Subtitle, Some(Ok(stream))) = (track.kind, stream)
                && !self.store.is_described(track.id, file.segment)
            {
                let source = SubtitleSource::open(&file.demuxer, stream);
                self.store.describe(track.id, file.segment, source);
            }
        }
    }

    /// Tells the store the video that the part of `file` shows, if one plays.
    fn describe_video(&self, file: &File, streams: Streams) {
        let video = streams.video.and_then(|stream| {
            let sample_aspect = video_sample_aspect(&file.demuxer, stream);
            let info = file.info().streams.get(stream);
            info.and_then(|info| match &info.kind {
                StreamKind::Video(video) => VideoGeometry::new(video, sample_aspect),
                _ => None,
            })
        });
        if let Some(video) = video {
            // The next part opens a while before it shows, so the time it starts at goes with it.
            let start = self.playable.segment_start(file.segment);
            self.store
                .set_video(file.segment, start.unwrap_or_default(), video);
        }
    }

    fn sink(&self) -> Sink {
        Sink {
            playable: self.playable.clone(),
            store: self.store.clone(),
        }
    }

    /// The streams of the tracks that play, in the file of `segment`.
    fn streams(&self, go: &Go, segment: usize) -> Streams {
        let tracks = self.playable.tracks().iter();
        let stream = |id: Option<TrackId>| {
            let track = tracks.clone().find(|track| Some(track.id) == id)?;
            let stream = track.stream(segment)?;
            usize::try_from(stream).ok()
        };
        Streams {
            video: stream(go.video),
            audio: stream(go.audio),
        }
    }

    /// Where the times of `file` lie in the [`Playable`].
    fn span(&self, file: &File) -> Span {
        let part = &self.playable.segments()[file.segment];
        let start = self.playable.segment_start(file.segment);
        let start = start.unwrap_or_default();
        let shift = start.as_nanos() - part.start.as_nanos();
        let is_last = file.segment + 1 == self.playable.segments().len();
        let open_end = is_last && runs_to_end(file.info(), part.end);
        Span {
            shift,
            start,
            end: (!open_end).then(|| MediaTime::from_nanos(part.end.as_nanos() + shift)),
        }
    }
}

fn source_error(error: SourceError) -> FfmpegError {
    match error {
        SourceError::Interrupted => FfmpegError::Interrupted,
        error => FfmpegError::Source(error),
    }
}
