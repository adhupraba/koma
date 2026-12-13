//! The sound thread: opens the device, and decodes the packets of one epoch into it.

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

use koma_audio::device::plan;
use koma_audio::{AudioError, Backend, OutputError, Stream, Writer, pipe};
use koma_core::{ChannelPosition, MediaTime, PlaybackError, Speed};
use koma_ffmpeg::{AudioDecoder, AudioFrame, FfmpegError};

use crate::core::{Input, Lane, Level};
use crate::decode::{Decoded, Decoding, Place, plus};
use crate::engine::{Message, Sound};
use crate::packets::PacketQueue;
use crate::worker::{Step, Worker};

/// How long the thread sleeps without work. Commands and packets wake it.
const REST: Duration = Duration::from_hours(1);

/// How long to wait for room in the device's full ring, which holds 200 ms.
const FULL: Duration = Duration::from_millis(50);

/// How often to look whether the sound runs out, while there are no packets.
const LOW: Duration = Duration::from_millis(10);

/// With so much sound in the device's ring playback can begin.
const READY: Duration = Duration::from_millis(100);

/// How much silence to ask for at a time. The writer believes a gap of up to 2 s at once.
const QUIET: i64 = 1_000_000_000;

/// What the engine asks for.
pub(crate) enum AudioCommand {
    /// Opens the default device in place of the one before. Every answer has this number.
    Open(u32),
    /// Closes the device.
    Close,
    /// Drops everything, and plays `queue` as `epoch`, from the Playable time `from` on.
    Attach {
        epoch: u32,
        queue: Arc<PacketQueue<AudioDecoder>>,
        from: MediaTime,
    },
    /// Drops everything.
    Detach,
    Speed(Speed),
    /// Lets the device sleep.
    Suspend,
    Resume,
}

/// The sound thread's work.
pub(crate) struct AudioWorker {
    backend: Box<dyn Backend>,
    /// Zero on the player's clock.
    origin: Instant,
    tell: Arc<dyn Fn(Message) + Send + Sync>,
    speed: Speed,
    output: Option<Output>,
}

/// An open device.
struct Output {
    /// The number of the request for it.
    device: u32,
    stream: Box<dyn Stream>,
    sleeps: bool,
    writer: Writer,
    /// What the writer is set up for.
    format: Option<Format>,
    playing: Option<Playing>,
}

struct Format {
    rate: u32,
    positions: Vec<ChannelPosition>,
}

/// One epoch. Times are Playable time.
struct Playing {
    epoch: u32,
    decoding: Decoding<AudioDecoder>,
    /// Everything is decoded.
    over: bool,
    /// Playback can run.
    ready: bool,
    /// The time to begin at, until there is sound for it.
    from: Option<MediaTime>,
    frame: AudioFrame,
    samples: Vec<f32>,
    /// Where the last sound ends.
    end: MediaTime,
    /// There is no sound up to this time.
    quiet: MediaTime,
}

impl Worker for AudioWorker {
    type Command = AudioCommand;

    fn command(&mut self, command: AudioCommand) {
        match command {
            AudioCommand::Open(device) => {
                // The old device goes first, because some systems let only one stream use it.
                self.output = None;
                match self.open(device) {
                    Ok(output) => self.output = Some(output),
                    Err(error) => self.answer(device, Err(error)),
                }
            }
            AudioCommand::Close => self.output = None,
            AudioCommand::Attach { epoch, queue, from } => {
                if let Some(output) = &mut self.output {
                    output.writer.flush(epoch, from);
                    // Without memory for these few empty shells nothing else works either.
                    output.playing = Playing::new(epoch, queue, from).ok();
                } else {
                    // Nobody hears it, and the demux thread need not wait for it.
                    queue.close();
                }
            }
            AudioCommand::Detach => {
                self.output
                    .iter_mut()
                    .for_each(|output| output.playing = None);
            }
            AudioCommand::Speed(speed) => {
                self.speed = speed;
                self.output
                    .iter_mut()
                    .for_each(|output| output.writer.set_speed(speed));
            }
            AudioCommand::Suspend => {
                if let Some(output) = &mut self.output {
                    // A device that refuses plays silence, because the engine has paused it.
                    let _ = output.stream.suspend();
                    output.sleeps = true;
                }
            }
            AudioCommand::Resume => {
                if let Some(output) = &mut self.output {
                    output.sleeps = false;
                    let (device, result) = (output.device, output.stream.play());
                    if result.is_err() {
                        // The core goes on without it, so no later epoch may wait for this stream.
                        self.output = None;
                    }
                    self.answer(device, result);
                }
            }
        }
    }

    fn step(&mut self) -> Step {
        let Some(output) = &mut self.output else {
            return Step::Wait(REST);
        };
        let Some(playing) = &mut output.playing else {
            return Step::Wait(REST);
        };
        // A sleeping device takes nothing, so nothing changes until it is resumed.
        let wait = |time| Step::Wait(if output.sleeps { REST } else { time });
        if !output.writer.drain() {
            return wait(FULL);
        }
        if playing.over {
            return Step::Wait(REST);
        }
        let level = match playing.next(&mut output.writer, &mut output.format) {
            Outcome::Go => return Step::Busy,
            Outcome::Wait(time) => return wait(time),
            Outcome::Tell(level) => level,
        };
        let (epoch, lane) = (playing.epoch, Lane::Audio);
        if matches!(level, Level::Broken(_)) {
            output.playing = None;
        }
        (self.tell)(Message::Input(Input::Level { epoch, lane, level }));
        Step::Busy
    }
}

/// What a step came to.
enum Outcome {
    /// There is more to do.
    Go,
    /// There is more to do, and something to tell.
    Tell(Level),
    /// There is nothing to do for this time, unless a packet comes.
    Wait(Duration),
}

impl AudioWorker {
    /// `origin` is zero on the player's clock.
    pub(crate) fn new(
        backend: Box<dyn Backend>,
        origin: Instant,
        tell: impl Fn(Message) + Send + Sync + 'static,
    ) -> Self {
        Self {
            backend,
            origin,
            tell: Arc::new(tell),
            speed: Speed::NORMAL,
            output: None,
        }
    }

    fn answer(&self, device: u32, result: Result<(), OutputError>) {
        (self.tell)(Message::Input(Input::Output { device, result }));
    }

    /// Opens the default device, and tells when it has started.
    fn open(&mut self, device: u32) -> Result<Output, OutputError> {
        let plan = plan(self.backend.device()?);
        let (mut writer, renderer, reader, controls) = pipe(&plan.format);
        // The sound server asks for sound ahead of the start, and the clock would run before anything is heard.
        controls.set_paused(true);
        let ended = {
            let tell = self.tell.clone();
            move |_| tell(Message::Input(Input::OutputLost { device }))
        };
        let stream = self
            .backend
            .open(&plan, renderer, self.origin, Box::new(ended))?;
        stream.play()?;
        writer.set_speed(self.speed);
        // Silence needs a format too, when no sound comes before it.
        let format = Format {
            rate: plan.format.rate,
            positions: plan.format.layout,
        };
        let format = format.set(&mut writer).ok();
        (self.tell)(Message::Sound(Sound {
            device,
            reader,
            controls,
        }));
        Ok(Output {
            device,
            stream,
            sleeps: false,
            writer,
            format,
            playing: None,
        })
    }
}

impl Format {
    /// Whether the frame has it.
    fn fits(&self, frame: &AudioFrame) -> bool {
        let positions = self.positions.iter().copied();
        self.rate == frame.sample_rate() && positions.eq(positions_of(frame))
    }

    /// Sets the writer up for it.
    fn set(self, writer: &mut Writer) -> Result<Self, AudioError> {
        writer
            .set_source(self.rate, self.positions.len(), &self.positions)
            .map(|()| self)
    }
}

fn positions_of(frame: &AudioFrame) -> impl Iterator<Item = ChannelPosition> {
    (0..frame.channel_count()).map(|channel| frame.channel_position(channel))
}

impl Drop for Playing {
    /// Nobody takes its packets any more, so the demux thread need not wait for them.
    fn drop(&mut self) {
        self.decoding.close();
    }
}

impl Playing {
    fn new(
        epoch: u32,
        queue: Arc<PacketQueue<AudioDecoder>>,
        from: MediaTime,
    ) -> Result<Self, FfmpegError> {
        Decoding::new(queue).and_then(|decoding| {
            AudioFrame::new().map(|frame| Self {
                epoch,
                decoding,
                over: false,
                ready: false,
                from: Some(from),
                frame,
                samples: Vec::new(),
                end: from,
                quiet: from,
            })
        })
    }

    /// Writes the next sound or silence. The writer has room.
    fn next(&mut self, writer: &mut Writer, format: &mut Option<Format>) -> Outcome {
        if self.quiet > self.end {
            self.write_silence(writer);
        } else {
            match self.decoding.next(&mut self.frame) {
                Decoded::Frame(place) => {
                    if self.write(place, writer, format).is_err() {
                        self.decoding.close();
                        return Outcome::Tell(Level::Broken(PlaybackError::UnsupportedCodec));
                    }
                }
                Decoded::Quiet(until) => self.quiet = until,
                Decoded::End(until) => {
                    writer.finish(Some(until));
                    self.over = true;
                    return Outcome::Tell(Level::Ended);
                }
                Decoded::Nothing => return Outcome::Go,
                Decoded::Dry if !self.ready => return Outcome::Wait(REST),
                Decoded::Dry if !writer.buffered().is_zero() => return Outcome::Wait(LOW),
                Decoded::Dry => {
                    self.ready = false;
                    return Outcome::Tell(Level::Starved);
                }
                Decoded::Broken(error) => return Outcome::Tell(Level::Broken(error)),
            }
        }
        if self.ready || writer.buffered() < READY {
            return Outcome::Go;
        }
        self.ready = true;
        Outcome::Tell(Level::Ready)
    }

    /// Writes some of the silence.
    fn write_silence(&mut self, writer: &mut Writer) {
        // From where the sound ends, because the writer does not believe a late start.
        writer.write(&[], Some(self.end));
        self.end = plus(self.end, QUIET).min(self.quiet);
        writer.write(&[], Some(self.end));
    }

    /// Writes what belongs to its part and to this epoch of the frame.
    fn write(
        &mut self,
        place: Place,
        writer: &mut Writer,
        format: &mut Option<Format>,
    ) -> Result<(), AudioError> {
        let frame = &self.frame;
        if !format.as_ref().is_some_and(|format| format.fits(frame)) {
            let new = Format {
                rate: frame.sample_rate(),
                positions: positions_of(frame).collect(),
            };
            *format = Some(new.set(writer)?);
        }
        let (count, channels) = (frame.sample_count(), frame.channel_count());
        // What the frame does not give stays silent.
        self.samples.clear();
        self.samples.resize(count * channels, 0.0);
        frame.copy_to_f32_interleaved(&mut self.samples);

        let time = frame.pts().map(|pts| place.time(pts));
        let block = Block {
            at: time.unwrap_or(self.end),
            rate: frame.sample_rate(),
            count,
        };
        let start = self.from.unwrap_or(place.start).max(place.start);
        let start = block.before(start);
        let end = place.end.map_or(count, |end| block.before(end));
        self.end = block.time(count);
        if start < end {
            self.from = None;
            let samples = &self.samples[start * channels..end * channels];
            writer.write(samples, time.map(|_| block.time(start)));
        }
        Ok(())
    }
}

/// The times of a block of frames.
struct Block {
    at: MediaTime,
    rate: u32,
    count: usize,
}

impl Block {
    /// How many of the frames come before `time`.
    fn before(&self, time: MediaTime) -> usize {
        let nanos = i128::from(time.as_nanos()) - i128::from(self.at.as_nanos());
        // Times are rounded, so a frame can seem to begin a moment earlier.
        let frames = (nanos * i128::from(self.rate) + 500_000_000) / 1_000_000_000;
        usize::try_from(frames.max(0)).map_or(self.count, |frames| frames.min(self.count))
    }

    /// When this frame begins.
    fn time(&self, frame: usize) -> MediaTime {
        let nanos = frame as u64 * 1_000_000_000 / u64::from(self.rate.max(1));
        plus(self.at, i64::try_from(nanos).unwrap_or(i64::MAX))
    }
}
