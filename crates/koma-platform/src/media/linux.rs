//! Linux MPRIS2 media controls built directly on `zbus 5` (ADR-0013, ADR-0061).
//!
//! Avoids `souvlaki 0.9.3`'s background `.unwrap()` panics (V-38). Specification:
//! <https://specifications.freedesktop.org/mpris-spec/latest/> (checked 2026-12-25).

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use async_io::{Async, Timer};
use futures_lite::{AsyncReadExt, StreamExt, future};
use zbus::connection::Builder;
use zbus::message::{Header, Type};
use zbus::zvariant::{ObjectPath, Value};
use zbus::{Connection, Message, MessageStream};

use super::{
    CommandHandler, DISPLAY_NAME, MPRIS_BUS_NAME, MPRIS_OBJECT_PATH, MediaBackend, MediaCommand,
    MediaControlsError, PlaybackStatus, SanitizedNowPlaying,
};

fn micros_to_duration(micros: i64) -> Option<Duration> {
    u64::try_from(micros).ok().map(Duration::from_micros)
}

fn playback_status_str(status: PlaybackStatus) -> &'static str {
    match status {
        PlaybackStatus::Stopped => "Stopped",
        PlaybackStatus::Playing => "Playing",
        PlaybackStatus::Paused => "Paused",
    }
}
use crate::SERVICE_ID;

const IFACE_ROOT: &str = "org.mpris.MediaPlayer2";
const IFACE_PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const IFACE_PROPS: &str = "org.freedesktop.DBus.Properties";
const TRACK_ID: &str = "/io/github/adhupraba/koma/track";
/// What can be done only while a film is open.
const FILM_FLAGS: [&str; 3] = ["CanPlay", "CanPause", "CanSeek"];
const DBUS_SERVICE: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_NAME_FLAG_DO_NOT_QUEUE: u32 = 4;
const DBUS_REPLY_PRIMARY_OWNER: u32 = 1;
const DBUS_REPLY_ALREADY_OWNER: u32 = 4;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

enum Update {
    Playback(PlaybackStatus),
    Metadata(SanitizedNowPlaying),
    Position(i64),
}

struct LinuxBackend {
    queue: Arc<Mutex<VecDeque<Update>>>,
    wake_tx: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl LinuxBackend {
    fn send(&mut self, update: Update) -> Result<(), MediaControlsError> {
        let alive = self.thread.as_ref().is_some_and(|t| !t.is_finished());
        lock(&self.queue).push_back(update);
        if !alive || self.wake_tx.write_all(&[1]).is_err() {
            return Err(MediaControlsError::Disconnected);
        }
        Ok(())
    }
}

impl MediaBackend for LinuxBackend {
    fn set_playback(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError> {
        self.send(Update::Playback(status))
    }

    fn set_metadata(&mut self, metadata: &SanitizedNowPlaying) -> Result<(), MediaControlsError> {
        self.send(Update::Metadata(metadata.clone()))
    }

    fn set_position(&mut self, position_us: i64) -> Result<(), MediaControlsError> {
        self.send(Update::Position(position_us))
    }
}

impl Drop for LinuxBackend {
    fn drop(&mut self) {
        let _ = self.wake_tx.shutdown(std::net::Shutdown::Write);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

pub(crate) fn start(handler: CommandHandler) -> Result<Box<dyn MediaBackend>, MediaControlsError> {
    start_with_bus(Builder::session(), handler, STARTUP_TIMEOUT)
}

fn start_with_bus(
    bus: zbus::Result<Builder<'static>>,
    handler: CommandHandler,
    startup_timeout: Duration,
) -> Result<Box<dyn MediaBackend>, MediaControlsError> {
    start_linux_with_bus(bus, handler, startup_timeout)
        .map(|b| Box::new(b) as Box<dyn MediaBackend>)
}

fn to_unavailable<E>(_: E) -> MediaControlsError {
    MediaControlsError::Unavailable
}

fn start_linux_with_bus(
    bus: zbus::Result<Builder<'static>>,
    handler: CommandHandler,
    startup_timeout: Duration,
) -> Result<LinuxBackend, MediaControlsError> {
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let worker_queue = Arc::clone(&queue);
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let started = UnixStream::pair()
        .and_then(|(wake_tx, wake_rx)| Async::new(wake_rx).map(|rx| (wake_tx, rx)))
        .and_then(|(wake_tx, wake_rx)| {
            thread::Builder::new()
                .name("media-controls".to_owned())
                .spawn(move || {
                    future::block_on(run(
                        bus,
                        wake_rx,
                        worker_queue,
                        handler,
                        ready_tx,
                        startup_timeout,
                    ));
                })
                .map(|thread| (wake_tx, thread))
        });
    finish_start(started, queue, ready_rx, startup_timeout)
}

fn finish_start(
    started: std::io::Result<(UnixStream, JoinHandle<()>)>,
    queue: Arc<Mutex<VecDeque<Update>>>,
    ready_rx: mpsc::Receiver<Result<(), MediaControlsError>>,
    startup_timeout: Duration,
) -> Result<LinuxBackend, MediaControlsError> {
    let Ok((wake_tx, thread)) = started else {
        return Err(to_unavailable(()));
    };
    let ready = ready_rx.recv_timeout(startup_timeout);
    drop(ready_rx);
    if let Ok(Ok(())) = ready {
        Ok(LinuxBackend {
            queue,
            wake_tx,
            thread: Some(thread),
        })
    } else {
        let _ = wake_tx.shutdown(std::net::Shutdown::Write);
        let _ = thread.join();
        Err(to_unavailable(()))
    }
}

enum NextEvent {
    Message(Option<zbus::Result<Message>>),
    Wake,
}

async fn connect_and_claim(
    bus: zbus::Result<Builder<'static>>,
) -> zbus::Result<(Connection, MessageStream)> {
    let connection = bus?.build().await?;
    // Activate MessageStream before RequestName so calls triggered by NameOwnerChanged are never dropped.
    let messages = MessageStream::from(&connection);
    let reply = connection
        .call_method(
            Some(DBUS_SERVICE),
            DBUS_PATH,
            Some(DBUS_SERVICE),
            "RequestName",
            &(MPRIS_BUS_NAME, DBUS_NAME_FLAG_DO_NOT_QUEUE),
        )
        .await?;
    let code: u32 = reply.body().deserialize()?;
    if code == DBUS_REPLY_PRIMARY_OWNER || code == DBUS_REPLY_ALREADY_OWNER {
        Ok((connection, messages))
    } else {
        Err(zbus::Error::Failure("mpris name unavailable".to_owned()))
    }
}

async fn run(
    bus: zbus::Result<Builder<'static>>,
    mut wake_rx: Async<UnixStream>,
    queue: Arc<Mutex<VecDeque<Update>>>,
    handler: CommandHandler,
    ready_tx: SyncSender<Result<(), MediaControlsError>>,
    startup_timeout: Duration,
) {
    let startup = future::or(connect_and_claim(bus), async {
        Timer::after(startup_timeout).await;
        Err(zbus::Error::Failure("mpris startup timeout".to_owned()))
    })
    .await;
    let Ok((connection, mut messages)) = startup else {
        let _ = ready_tx.send(Err(MediaControlsError::Unavailable));
        return;
    };
    if ready_tx.send(Ok(())).is_err() {
        return;
    }

    let mut state = ServiceState::default();
    let mut buf = [0_u8; 32];
    loop {
        let event = future::or(async { NextEvent::Message(messages.next().await) }, async {
            if matches!(wake_rx.read(&mut buf).await, Ok(1..)) {
                NextEvent::Wake
            } else {
                NextEvent::Message(None)
            }
        })
        .await;
        match event {
            NextEvent::Message(Some(Ok(message))) => {
                state.handle_message(&connection, &message, &*handler).await;
            }
            NextEvent::Message(None | Some(Err(_))) => break,
            NextEvent::Wake => {
                drain_updates(&connection, &queue, &mut state).await;
            }
        }
    }
}

async fn drain_updates(
    connection: &Connection,
    queue: &Mutex<VecDeque<Update>>,
    state: &mut ServiceState,
) {
    let updates: Vec<Update> = lock(queue).drain(..).collect();
    for update in updates {
        match update {
            Update::Playback(status) => {
                let had_film = state.has_film();
                state.status = status;
                let mut changed = HashMap::new();
                changed.insert(
                    "PlaybackStatus",
                    Value::from(playback_status_str(state.status)),
                );
                if state.has_film() != had_film {
                    for flag in FILM_FLAGS {
                        changed.insert(flag, Value::from(state.has_film()));
                    }
                }
                emit_changed(connection, IFACE_PLAYER, changed).await;
            }
            Update::Metadata(metadata) => {
                state.metadata = metadata;
                let mut changed = HashMap::new();
                changed.insert("Metadata", Value::from(state.metadata_map(TRACK_ID)));
                emit_changed(connection, IFACE_PLAYER, changed).await;
            }
            Update::Position(position_us) => {
                state.position_us = position_us;
            }
        }
    }
}

#[derive(Default)]
struct ServiceState {
    status: PlaybackStatus,
    metadata: SanitizedNowPlaying,
    position_us: i64,
}

fn track_path(raw: &str) -> Option<ObjectPath<'_>> {
    ObjectPath::try_from(raw).ok()
}

impl ServiceState {
    /// Whether there is something to steer: desktops show an entry for a player that can play.
    fn has_film(&self) -> bool {
        self.status != PlaybackStatus::Stopped
    }

    fn metadata_map<'a>(&'a self, track_id: &'a str) -> HashMap<&'static str, Value<'a>> {
        let mut map = HashMap::new();
        if let Some(path) = track_path(track_id) {
            map.insert("mpris:trackid", Value::from(path));
        }
        if let Some(title) = self.metadata.title.as_deref() {
            map.insert("xesam:title", Value::from(title));
        }
        if let Some(album) = self.metadata.album.as_deref() {
            map.insert("xesam:album", Value::from(album));
        }
        if let Some(art_url) = self.metadata.art_url.as_deref() {
            map.insert("mpris:artUrl", Value::from(art_url));
        }
        if let Some(subtitle) = &self.metadata.subtitle {
            map.insert("xesam:artist", Value::from(vec![subtitle.as_str()]));
        }
        if let Some(duration_us) = self.metadata.duration_us {
            map.insert("mpris:length", Value::from(duration_us));
        }
        map
    }

    fn properties_for(&self, iface: &str) -> Option<HashMap<&'static str, Value<'_>>> {
        let mut map = HashMap::new();
        match iface {
            IFACE_ROOT => {
                map.insert("CanQuit", Value::from(true));
                map.insert("CanRaise", Value::from(true));
                map.insert("HasTrackList", Value::from(false));
                map.insert("Identity", Value::from(DISPLAY_NAME));
                map.insert("DesktopEntry", Value::from(SERVICE_ID));
                map.insert("SupportedUriSchemes", Value::from(Vec::<String>::new()));
                map.insert("SupportedMimeTypes", Value::from(Vec::<String>::new()));
                Some(map)
            }
            IFACE_PLAYER => {
                map.insert(
                    "PlaybackStatus",
                    Value::from(playback_status_str(self.status)),
                );
                map.insert("Metadata", Value::from(self.metadata_map(TRACK_ID)));
                map.insert("Position", Value::from(self.position_us));
                map.insert("Rate", Value::from(1.0_f64));
                map.insert("MinimumRate", Value::from(1.0_f64));
                map.insert("MaximumRate", Value::from(1.0_f64));
                for flag in FILM_FLAGS {
                    map.insert(flag, Value::from(self.has_film()));
                }
                // Next and previous do nothing until Koma has a queue.
                map.insert("CanGoNext", Value::from(false));
                map.insert("CanGoPrevious", Value::from(false));
                map.insert("CanControl", Value::from(true));
                Some(map)
            }
            _ => None,
        }
    }

    async fn handle_message(
        &self,
        connection: &Connection,
        message: &Message,
        handler: &(dyn Fn(MediaCommand) + Send + Sync),
    ) {
        let header = message.header();
        let (Type::MethodCall, Some(MPRIS_OBJECT_PATH), Some(iface), Some(member)) = (
            header.message_type(),
            header.path().map(ObjectPath::as_str),
            header.interface().map(zbus::names::InterfaceName::as_str),
            header.member().map(zbus::names::MemberName::as_str),
        ) else {
            return;
        };
        match (iface, member) {
            (IFACE_PROPS, "Get" | "GetAll") => {
                self.handle_props(connection, &header, message, member)
                    .await;
            }
            (IFACE_PROPS, "Set") => {
                send_error(
                    connection,
                    &header,
                    "org.freedesktop.DBus.Error.PropertyReadOnly",
                )
                .await;
            }
            (IFACE_ROOT, "Raise") => {
                handler(MediaCommand::Raise);
                reply_empty(connection, &header).await;
            }
            (IFACE_ROOT, "Quit") => {
                handler(MediaCommand::Quit);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Play") => {
                handler(MediaCommand::Play);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Pause") => {
                handler(MediaCommand::Pause);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "PlayPause") => {
                handler(MediaCommand::TogglePlayPause);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Stop") => {
                handler(MediaCommand::Stop);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Next") => {
                handler(MediaCommand::Next);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Previous") => {
                handler(MediaCommand::Previous);
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "Seek") => {
                let Ok(offset_us) = message.body().deserialize::<i64>() else {
                    send_error(
                        connection,
                        &header,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                    )
                    .await;
                    return;
                };
                handler(MediaCommand::SeekRelative(offset_us));
                reply_empty(connection, &header).await;
            }
            (IFACE_PLAYER, "SetPosition") => {
                let body = message.body();
                let Ok((track, pos_us)) = body.deserialize::<(ObjectPath<'_>, i64)>() else {
                    send_error(
                        connection,
                        &header,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                    )
                    .await;
                    return;
                };
                if track.as_str() == TRACK_ID
                    && let Some(pos) = micros_to_duration(pos_us)
                {
                    handler(MediaCommand::SeekAbsolute(pos));
                }
                reply_empty(connection, &header).await;
            }
            _ => {
                send_error(
                    connection,
                    &header,
                    "org.freedesktop.DBus.Error.UnknownMethod",
                )
                .await;
            }
        }
    }
    async fn handle_props(
        &self,
        connection: &Connection,
        header: &Header<'_>,
        message: &Message,
        member: &str,
    ) {
        let body = message.body();
        if member == "Get" {
            let Ok((target_iface, prop)) = body.deserialize::<(&str, &str)>() else {
                send_error(connection, header, "org.freedesktop.DBus.Error.InvalidArgs").await;
                return;
            };
            let Some(mut props) = self.properties_for(target_iface) else {
                send_error(
                    connection,
                    header,
                    "org.freedesktop.DBus.Error.UnknownInterface",
                )
                .await;
                return;
            };
            match props.remove(prop) {
                Some(value) => reply_value(connection, header, &value).await,
                None => {
                    send_error(
                        connection,
                        header,
                        "org.freedesktop.DBus.Error.UnknownProperty",
                    )
                    .await;
                }
            }
            return;
        }
        let Ok(target_iface) = body.deserialize::<&str>() else {
            send_error(connection, header, "org.freedesktop.DBus.Error.InvalidArgs").await;
            return;
        };
        match self.properties_for(target_iface) {
            Some(props) => reply_props(connection, header, &props).await,
            None => {
                send_error(
                    connection,
                    header,
                    "org.freedesktop.DBus.Error.UnknownInterface",
                )
                .await;
            }
        }
    }
}

async fn send_built(connection: &Connection, built: zbus::Result<Message>) {
    if let Ok(message) = built {
        let _ = connection.send(&message).await;
    }
}

async fn reply_empty(connection: &Connection, header: &Header<'_>) {
    send_built(
        connection,
        Message::method_return(header).and_then(|b| b.build(&())),
    )
    .await;
}

async fn reply_value(connection: &Connection, header: &Header<'_>, body: &Value<'_>) {
    send_built(
        connection,
        Message::method_return(header).and_then(|b| b.build(body)),
    )
    .await;
}

async fn reply_props(
    connection: &Connection,
    header: &Header<'_>,
    body: &HashMap<&'static str, Value<'_>>,
) {
    send_built(
        connection,
        Message::method_return(header).and_then(|b| b.build(body)),
    )
    .await;
}

async fn send_error(connection: &Connection, header: &Header<'_>, name: &str) {
    send_built(
        connection,
        Message::error(header, name).and_then(|b| b.build(&"")),
    )
    .await;
}

async fn emit_changed(connection: &Connection, iface: &str, changed: HashMap<&str, Value<'_>>) {
    let invalidated: Vec<&str> = Vec::new();
    send_built(
        connection,
        Message::signal(MPRIS_OBJECT_PATH, IFACE_PROPS, "PropertiesChanged")
            .and_then(|b| b.build(&(iface, changed, invalidated))),
    )
    .await;
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::env;
    use std::process::Command;
    use std::sync::mpsc::channel;
    use zbus::Guid;
    use zbus::zvariant::OwnedValue;

    const DEADLINE: Duration = Duration::from_secs(10);
    const CHILD: &str = "KOMA_TEST_MEDIA_CONTROLS";

    enum NameReply {
        Code(u32),
        Error,
        BadType,
    }

    struct FakeBus {
        connection: Option<Connection>,
        conn_rx: mpsc::Receiver<Connection>,
        serving: JoinHandle<()>,
    }

    impl FakeBus {
        fn start(socket: UnixStream, name_reply: NameReply) -> (Self, mpsc::Receiver<Message>) {
            let (conn_tx, conn_rx) = mpsc::sync_channel(1);
            let (tx, rx) = channel();
            let serving = thread::spawn(move || {
                future::block_on(async move {
                    let calls = Builder::async_io_unix_stream(socket)
                        .server(Guid::generate())
                        .unwrap()
                        .p2p()
                        .build_message_stream()
                        .await
                        .unwrap();
                    let bus = Connection::from(&calls);
                    let _ = conn_tx.send(bus.clone());
                    let mut calls = calls;
                    while let Some(Ok(msg)) = calls.next().await {
                        let header = msg.header();
                        match header.member().map(zbus::names::MemberName::as_str) {
                            Some("Hello") => {
                                let reply = Message::method_return(&header)
                                    .unwrap()
                                    .build(&":1.42")
                                    .unwrap();
                                let _ = bus.send(&reply).await;
                            }
                            Some("RequestName") => {
                                let (name, flags): (String, u32) =
                                    msg.body().deserialize().unwrap();
                                assert_eq!(name, MPRIS_BUS_NAME);
                                assert_eq!(flags, DBUS_NAME_FLAG_DO_NOT_QUEUE);
                                let reply = match name_reply {
                                    NameReply::Code(code) => Message::method_return(&header)
                                        .unwrap()
                                        .build(&code)
                                        .unwrap(),
                                    NameReply::Error => {
                                        Message::error(&header, "org.freedesktop.DBus.Error.Failed")
                                            .unwrap()
                                            .build(&"")
                                            .unwrap()
                                    }
                                    NameReply::BadType => Message::method_return(&header)
                                        .unwrap()
                                        .build(&"bad")
                                        .unwrap(),
                                };
                                let _ = bus.send(&reply).await;
                            }
                            _ => {
                                let _ = tx.send(msg);
                            }
                        }
                    }
                });
            });
            (
                Self {
                    connection: None,
                    conn_rx,
                    serving,
                },
                rx,
            )
        }

        fn conn(&mut self) -> &Connection {
            if self.connection.is_none() {
                self.connection = Some(self.conn_rx.recv_timeout(DEADLINE).unwrap());
            }
            self.connection.as_ref().unwrap()
        }

        fn send_msg(&mut self, msg: &Message) {
            let conn = self.conn().clone();
            future::block_on(conn.send(msg)).unwrap();
        }

        fn close(mut self) {
            let conn = self.conn().clone();
            future::block_on(conn.close()).unwrap();
            let _ = self.serving.join();
        }
    }

    fn ignore_command(_: MediaCommand) {}

    fn wait_reply(rx: &mpsc::Receiver<Message>) -> Message {
        rx.recv_timeout(DEADLINE).unwrap()
    }

    #[test]
    fn mpris_session_handles_properties_and_commands() {
        let (client, server) = UnixStream::pair().unwrap();
        let (mut bus, incoming) = FakeBus::start(server, NameReply::Code(DBUS_REPLY_PRIMARY_OWNER));
        let (cmd_tx, cmd_rx) = channel();
        let handler: CommandHandler = Arc::new(move |cmd| {
            let _ = cmd_tx.send(cmd);
        });
        let handler_weak = Arc::downgrade(&handler);
        let backend =
            start_with_bus(Ok(Builder::async_io_unix_stream(client)), handler, DEADLINE).unwrap();
        assert_eq!(handler_weak.strong_count(), 1);

        macro_rules! call {
            ($iface:expr, $member:expr, $body:expr) => {{
                let msg = Message::method_call(MPRIS_OBJECT_PATH, $member)
                    .unwrap()
                    .interface($iface)
                    .unwrap()
                    .build(&$body)
                    .unwrap();
                bus.send_msg(&msg);
            }};
        }

        call!(IFACE_PROPS, "GetAll", IFACE_ROOT);
        let root: HashMap<String, OwnedValue> = wait_reply(&incoming).body().deserialize().unwrap();
        assert_eq!(
            root.get("Identity")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            DISPLAY_NAME
        );
        assert_eq!(
            root.get("DesktopEntry")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            SERVICE_ID
        );

        call!(IFACE_PROPS, "Get", (IFACE_PLAYER, "PlaybackStatus"));
        let status: OwnedValue = wait_reply(&incoming).body().deserialize().unwrap();
        assert_eq!(status.downcast_ref::<&str>().unwrap(), "Stopped");

        assert_props_errors(&mut bus, &incoming);

        for (iface, method, expected) in [
            (IFACE_ROOT, "Raise", MediaCommand::Raise),
            (IFACE_ROOT, "Quit", MediaCommand::Quit),
            (IFACE_PLAYER, "Play", MediaCommand::Play),
            (IFACE_PLAYER, "Pause", MediaCommand::Pause),
            (IFACE_PLAYER, "PlayPause", MediaCommand::TogglePlayPause),
            (IFACE_PLAYER, "Stop", MediaCommand::Stop),
            (IFACE_PLAYER, "Next", MediaCommand::Next),
            (IFACE_PLAYER, "Previous", MediaCommand::Previous),
        ] {
            call!(iface, method, ());
            assert_eq!(
                wait_reply(&incoming).header().message_type(),
                Type::MethodReturn
            );
            assert_eq!(cmd_rx.recv_timeout(DEADLINE).unwrap(), expected);
        }

        call!(IFACE_PLAYER, "Seek", -5_000_000_i64);
        assert_eq!(
            wait_reply(&incoming).header().message_type(),
            Type::MethodReturn
        );
        assert_eq!(
            cmd_rx.recv_timeout(DEADLINE).unwrap(),
            MediaCommand::SeekRelative(-5_000_000)
        );
        call!(IFACE_PLAYER, "Seek", "bad");
        assert_eq!(wait_reply(&incoming).header().message_type(), Type::Error);

        let track = ObjectPath::try_from(TRACK_ID).unwrap();
        call!(IFACE_PLAYER, "SetPosition", (track.clone(), 2_500_000_i64));
        assert_eq!(
            wait_reply(&incoming).header().message_type(),
            Type::MethodReturn
        );
        assert_eq!(
            cmd_rx.recv_timeout(DEADLINE).unwrap(),
            MediaCommand::SeekAbsolute(Duration::from_millis(2500))
        );
        let wrong_track = ObjectPath::try_from("/wrong/track").unwrap();
        call!(IFACE_PLAYER, "SetPosition", (wrong_track, 1_000_000_i64));
        assert_eq!(
            wait_reply(&incoming).header().message_type(),
            Type::MethodReturn
        );
        call!(IFACE_PLAYER, "SetPosition", (track, -10_i64));
        assert_eq!(
            wait_reply(&incoming).header().message_type(),
            Type::MethodReturn
        );
        assert!(cmd_rx.try_recv().is_err());
        call!(IFACE_PLAYER, "SetPosition", "bad");
        assert_eq!(wait_reply(&incoming).header().message_type(), Type::Error);

        // Dropping the backend synchronously joins the worker thread and drops `handler`.
        drop(backend);
        assert_eq!(handler_weak.strong_count(), 0);
        let _ = bus.serving.join();
    }

    #[test]
    fn mpris_session_emits_updates_and_reports_disconnect() {
        let (client, server) = UnixStream::pair().unwrap();
        let (mut bus, incoming) = FakeBus::start(server, NameReply::Code(DBUS_REPLY_PRIMARY_OWNER));
        let handler: CommandHandler = Arc::new(ignore_command);
        ignore_command(MediaCommand::Play);
        let mut backend =
            start_linux_with_bus(Ok(Builder::async_io_unix_stream(client)), handler, DEADLINE)
                .unwrap();
        macro_rules! call {
            ($iface:expr, $member:expr, $body:expr) => {{
                let msg = Message::method_call(MPRIS_OBJECT_PATH, $member)
                    .unwrap()
                    .interface($iface)
                    .unwrap()
                    .build(&$body)
                    .unwrap();
                bus.send_msg(&msg);
            }};
        }

        // Messages for other object paths are ignored; wait for the next valid reply to prove it ran.
        let other = Message::method_call("/other/path", "Play")
            .unwrap()
            .interface(IFACE_PLAYER)
            .unwrap()
            .build(&())
            .unwrap();
        bus.send_msg(&other);
        let conn = bus.conn().clone();
        future::block_on(send_built(&conn, Err(zbus::Error::Failure("x".to_owned()))));

        backend.set_playback(PlaybackStatus::Playing).unwrap();
        assert_props_changed(&wait_reply(&incoming), "PlaybackStatus");

        backend.set_playback(PlaybackStatus::Paused).unwrap();
        assert_props_changed(&wait_reply(&incoming), "PlaybackStatus");

        // Send Position before Metadata so waiting for Metadata's PropertiesChanged guarantees Position was drained.
        backend.set_position(12_345).unwrap();
        let meta = SanitizedNowPlaying {
            title: Some("Glass Harbour".to_owned()),
            subtitle: Some("Alice".to_owned()),
            album: Some("Series".to_owned()),
            art_url: Some("https://cdn.example.invalid/p.jpg".to_owned()),
            duration_us: Some(60_000_000),
        };
        backend.set_metadata(&meta).unwrap();
        assert_props_changed(&wait_reply(&incoming), "Metadata");

        call!(IFACE_PROPS, "Get", (IFACE_PLAYER, "Position"));
        let pos: OwnedValue = wait_reply(&incoming).body().deserialize().unwrap();
        assert_eq!(pos.downcast_ref::<i64>().unwrap(), 12_345);

        call!(IFACE_PROPS, "GetAll", IFACE_PLAYER);
        let player: HashMap<String, OwnedValue> =
            wait_reply(&incoming).body().deserialize().unwrap();
        assert_eq!(
            player
                .get("PlaybackStatus")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            "Paused"
        );
        assert_mpris_metadata(player.get("Metadata").unwrap());

        // Closing the bus ends the worker loop; joining it guarantees subsequent sends report Disconnected.
        bus.close();
        backend.thread.take().unwrap().join().unwrap();
        assert_eq!(
            backend.set_playback(PlaybackStatus::Stopped),
            Err(MediaControlsError::Disconnected)
        );
        drop(backend);
    }

    fn assert_props_errors(bus: &mut FakeBus, incoming: &mpsc::Receiver<Message>) {
        macro_rules! call {
            ($iface:expr, $member:expr, $body:expr) => {{
                let msg = Message::method_call(MPRIS_OBJECT_PATH, $member)
                    .unwrap()
                    .interface($iface)
                    .unwrap()
                    .build(&$body)
                    .unwrap();
                bus.send_msg(&msg);
            }};
        }
        call!(IFACE_PROPS, "Get", (IFACE_PLAYER, "Missing"));
        assert_eq!(
            wait_reply(incoming).header().error_name().unwrap(),
            "org.freedesktop.DBus.Error.UnknownProperty"
        );
        call!(IFACE_PROPS, "Get", ("org.example.Unknown", "Position"));
        assert_eq!(
            wait_reply(incoming).header().error_name().unwrap(),
            "org.freedesktop.DBus.Error.UnknownInterface"
        );
        call!(IFACE_PROPS, "Get", 7_u32);
        assert_eq!(wait_reply(incoming).header().message_type(), Type::Error);
        call!(IFACE_PROPS, "GetAll", "org.example.Unknown");
        assert_eq!(
            wait_reply(incoming).header().error_name().unwrap(),
            "org.freedesktop.DBus.Error.UnknownInterface"
        );
        call!(IFACE_PROPS, "GetAll", 7_u32);
        assert_eq!(wait_reply(incoming).header().message_type(), Type::Error);
        call!(IFACE_PROPS, "Set", (IFACE_PLAYER, "Position", 1_i64));
        assert_eq!(
            wait_reply(incoming).header().error_name().unwrap(),
            "org.freedesktop.DBus.Error.PropertyReadOnly"
        );
        call!(IFACE_PLAYER, "Unknown", ());
        assert_eq!(wait_reply(incoming).header().message_type(), Type::Error);
    }

    /// What a `PropertiesChanged` of the player tells, in the order of the names.
    fn changed_of(sig: &Message) -> BTreeMap<String, OwnedValue> {
        assert_eq!(sig.header().member().unwrap().as_str(), "PropertiesChanged");
        let (iface, changed, _): (String, BTreeMap<String, OwnedValue>, Vec<String>) =
            sig.body().deserialize().unwrap();
        assert_eq!(iface, IFACE_PLAYER);
        changed
    }

    fn flag_of(properties: &BTreeMap<String, OwnedValue>, name: &str) -> bool {
        properties
            .get(name)
            .unwrap()
            .downcast_ref::<bool>()
            .unwrap()
    }

    fn player_properties(
        bus: &mut FakeBus,
        incoming: &mpsc::Receiver<Message>,
    ) -> BTreeMap<String, OwnedValue> {
        let call = Message::method_call(MPRIS_OBJECT_PATH, "GetAll")
            .unwrap()
            .interface(IFACE_PROPS)
            .unwrap()
            .build(&IFACE_PLAYER)
            .unwrap();
        bus.send_msg(&call);
        wait_reply(incoming).body().deserialize().unwrap()
    }

    fn started() -> (FakeBus, mpsc::Receiver<Message>, LinuxBackend) {
        let (client, server) = UnixStream::pair().unwrap();
        let (bus, incoming) = FakeBus::start(server, NameReply::Code(DBUS_REPLY_PRIMARY_OWNER));
        let handler: CommandHandler = Arc::new(ignore_command);
        let backend =
            start_linux_with_bus(Ok(Builder::async_io_unix_stream(client)), handler, DEADLINE)
                .unwrap();
        (bus, incoming, backend)
    }

    #[test]
    fn nothing_can_be_played_while_stopped() {
        let (mut bus, incoming, mut backend) = started();
        // Status before each reading, and whether there is something to steer then.
        for (status, film) in [
            (None, false),
            (Some(PlaybackStatus::Playing), true),
            (Some(PlaybackStatus::Paused), true),
            (Some(PlaybackStatus::Stopped), false),
        ] {
            if let Some(status) = status {
                backend.set_playback(status).unwrap();
                changed_of(&wait_reply(&incoming));
            }
            let player = player_properties(&mut bus, &incoming);
            for (name, expected) in [
                ("CanPlay", film),
                ("CanPause", film),
                ("CanSeek", film),
                ("CanGoNext", false),
                ("CanGoPrevious", false),
                ("CanControl", true),
            ] {
                assert_eq!(flag_of(&player, name), expected, "{name} at {status:?}");
            }
        }
        drop(backend);
        bus.close();
    }

    #[test]
    fn the_flags_are_told_with_the_status() {
        let (bus, incoming, mut backend) = started();
        let with_flags = ["CanPause", "CanPlay", "CanSeek", "PlaybackStatus"];
        let alone = ["PlaybackStatus"];
        for (status, names, film) in [
            (PlaybackStatus::Playing, &with_flags[..], true),
            (PlaybackStatus::Paused, &alone[..], true),
            (PlaybackStatus::Stopped, &with_flags[..], false),
            (PlaybackStatus::Paused, &with_flags[..], true),
        ] {
            backend.set_playback(status).unwrap();
            let changed = changed_of(&wait_reply(&incoming));
            assert!(changed.keys().eq(names.iter()), "{status:?}: {changed:?}");
            for name in names.iter().filter(|name| name.starts_with("Can")) {
                assert_eq!(flag_of(&changed, name), film, "{name} at {status:?}");
            }
        }
        drop(backend);
        bus.close();
    }

    fn assert_props_changed(sig: &Message, expected_key: &str) {
        let h = sig.header();
        assert_eq!(h.message_type(), Type::Signal);
        assert_eq!(h.path().unwrap().as_str(), MPRIS_OBJECT_PATH);
        assert_eq!(h.interface().unwrap().as_str(), IFACE_PROPS);
        assert_eq!(h.member().unwrap().as_str(), "PropertiesChanged");
        let (iface, changed, invalidated): (String, HashMap<String, OwnedValue>, Vec<String>) =
            sig.body().deserialize().unwrap();
        assert_eq!(iface, IFACE_PLAYER);
        assert!(changed.contains_key(expected_key));
        assert!(invalidated.is_empty());
    }

    fn assert_mpris_metadata(raw: &OwnedValue) {
        let meta: HashMap<String, OwnedValue> = raw.try_clone().unwrap().try_into().unwrap();
        let track = meta.get("mpris:trackid").unwrap();
        assert_eq!(
            track.downcast_ref::<ObjectPath<'_>>().unwrap().as_str(),
            TRACK_ID
        );
        assert_eq!(
            meta.get("xesam:title")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            "Glass Harbour"
        );
        assert_eq!(
            meta.get("xesam:album")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            "Series"
        );
        assert_eq!(
            meta.get("mpris:artUrl")
                .unwrap()
                .downcast_ref::<&str>()
                .unwrap(),
            "https://cdn.example.invalid/p.jpg"
        );
        assert_eq!(
            meta.get("mpris:length")
                .unwrap()
                .downcast_ref::<i64>()
                .unwrap(),
            60_000_000
        );
        let artists: Vec<String> = meta
            .get("xesam:artist")
            .unwrap()
            .try_clone()
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(artists, vec!["Alice"]);
    }

    #[test]
    fn start_reports_unavailable_when_name_refused_or_bus_fails() {
        assert_eq!(micros_to_duration(-1), None);
        assert_eq!(micros_to_duration(0), Some(Duration::ZERO));
        assert_eq!(
            micros_to_duration(1_500_000),
            Some(Duration::from_millis(1500))
        );
        assert!(
            !ServiceState::default()
                .metadata_map("not-a-path")
                .contains_key("mpris:trackid")
        );
        let (_tx, rx) = mpsc::sync_channel(1);
        assert_eq!(
            finish_start(
                Err(std::io::Error::other("pipe")),
                Arc::new(Mutex::new(VecDeque::new())),
                rx,
                DEADLINE
            )
            .err(),
            Some(MediaControlsError::Unavailable)
        );
        let (client, server) = UnixStream::pair().unwrap();
        let (bus, _rx) = FakeBus::start(server, NameReply::Code(DBUS_REPLY_PRIMARY_OWNER));
        let (_wake_tx, wake_rx) = UnixStream::pair().unwrap();
        let (dropped_tx, dropped_rx) = mpsc::sync_channel(1);
        drop(dropped_rx);
        future::block_on(run(
            Ok(Builder::async_io_unix_stream(client)),
            Async::new(wake_rx).unwrap(),
            Arc::new(Mutex::new(VecDeque::new())),
            Arc::new(ignore_command),
            dropped_tx,
            DEADLINE,
        ));
        bus.close();
        let handler: CommandHandler = Arc::new(ignore_command);
        for reply in [NameReply::Code(3), NameReply::Error, NameReply::BadType] {
            let (client, server) = UnixStream::pair().unwrap();
            let (bus, _rx) = FakeBus::start(server, reply);
            assert_eq!(
                start_with_bus(
                    Ok(Builder::async_io_unix_stream(client)),
                    Arc::clone(&handler),
                    DEADLINE
                )
                .err(),
                Some(MediaControlsError::Unavailable)
            );
            bus.close();
        }

        assert_eq!(
            start_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                Arc::clone(&handler),
                DEADLINE
            )
            .err(),
            Some(MediaControlsError::Unavailable)
        );

        let (client, _server) = UnixStream::pair().unwrap();
        assert_eq!(
            start_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                handler,
                Duration::from_millis(40)
            )
            .err(),
            Some(MediaControlsError::Unavailable)
        );
    }

    #[test]
    fn start_with_missing_session_bus_returns_unavailable() {
        if env::var_os(CHILD).is_some() {
            assert_eq!(
                super::super::MediaControls::start(ignore_command).err(),
                Some(MediaControlsError::Unavailable)
            );
            return;
        }
        let name = "media::linux::tests::start_with_missing_session_bus_returns_unavailable";
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/koma-test-mpris.sock",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
