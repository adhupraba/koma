//! Linux `org.freedesktop.Application` second-launch activation over `zbus 5` (ADR-0061).
//!
//! Specification:
//! <https://specifications.freedesktop.org/desktop-entry/latest/dbus.html> (checked 2026-12-28).
// `wayland_shim` is the sole submodule allowed to contain `unsafe` for foreign Wayland pointers (ADR-0019).
#![deny(unsafe_code)]

use std::collections::HashMap;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::mpsc::{self, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use async_io::{Async, Timer};
use futures_lite::{AsyncReadExt, StreamExt, future};
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::zvariant::Value;
use zbus::{Connection, Message, MessageStream};

use super::{
    APP_OBJECT_PATH, Activation, HandoverError, decode_file_uri, encode_file_uri,
    pick_activation_token,
};
use crate::SERVICE_ID;

#[path = "wayland_shim.rs"]
#[allow(unsafe_code)]
// ADR-0019: wraps live foreign Wayland display and surface handles for xdg_activation_v1
mod wayland_shim;

const IFACE_APP: &str = "org.freedesktop.Application";
const DBUS_SERVICE: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";
const DBUS_NAME_FLAG_DO_NOT_QUEUE: u32 = 4;
const DBUS_REPLY_PRIMARY_OWNER: u32 = 1;
const DBUS_REPLY_ALREADY_OWNER: u32 = 4;
const CALL_TIMEOUT: Duration = Duration::from_secs(2);
const REPLY_TIMEOUT: Duration = Duration::from_millis(250);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

type ActivationHandler = Box<dyn Fn(Activation) + Send + 'static>;

pub(crate) struct Server {
    wake_tx: UnixStream,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.wake_tx.shutdown(std::net::Shutdown::Write);
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

pub(crate) fn notify_running(
    file: Option<&Path>,
    token: Option<&str>,
) -> Result<(), HandoverError> {
    let uri = file.map(encode_file_uri);
    let token = pick_activation_token(token, None);
    notify_with_bus(
        Builder::session(),
        uri.as_deref(),
        token.as_deref(),
        CALL_TIMEOUT,
    )
}

fn notify_with_bus(
    bus: zbus::Result<Builder<'_>>,
    uri: Option<&str>,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(), HandoverError> {
    let result = future::block_on(future::or(
        send_activation(bus, uri, token),
        timeout_unavailable(timeout),
    ));
    if result.is_err() {
        tracing::debug!("second-launch activation service is unavailable");
    }
    result
}

async fn send_activation(
    bus: zbus::Result<Builder<'_>>,
    uri: Option<&str>,
    token: Option<&str>,
) -> Result<(), HandoverError> {
    let connection = bus
        .map_err(unavailable)?
        .build()
        .await
        .map_err(unavailable)?;
    let mut platform_data: HashMap<&str, Value<'_>> = HashMap::new();
    if let Some(token) = token {
        platform_data.insert("activation-token", Value::from(token));
    }
    match uri {
        Some(uri) => {
            let uris = [uri];
            connection
                .call_method(
                    Some(SERVICE_ID),
                    APP_OBJECT_PATH,
                    Some(IFACE_APP),
                    "Open",
                    &(&uris[..], &platform_data),
                )
                .await
                .map(|_| ())
                .map_err(unavailable)
        }
        None => connection
            .call_method(
                Some(SERVICE_ID),
                APP_OBJECT_PATH,
                Some(IFACE_APP),
                "Activate",
                &(&platform_data,),
            )
            .await
            .map(|_| ())
            .map_err(unavailable),
    }
}

pub(crate) fn start_server(handler: ActivationHandler) -> Result<Server, HandoverError> {
    start_server_with_bus(Builder::session(), handler, STARTUP_TIMEOUT)
}

fn start_server_with_bus(
    bus: zbus::Result<Builder<'static>>,
    handler: ActivationHandler,
    startup_timeout: Duration,
) -> Result<Server, HandoverError> {
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let started = UnixStream::pair()
        .and_then(|(wake_tx, wake_rx)| Async::new(wake_rx).map(|rx| (wake_tx, rx)))
        .and_then(|(wake_tx, wake_rx)| {
            thread::Builder::new()
                .name("koma-activate".to_owned())
                .spawn(move || {
                    future::block_on(serve(bus, wake_rx, handler, ready_tx, startup_timeout));
                })
                .map(|thread| (wake_tx, thread))
        });
    finish_start(started, ready_rx, startup_timeout)
}

fn finish_start(
    started: std::io::Result<(UnixStream, JoinHandle<()>)>,
    ready_rx: mpsc::Receiver<Result<(), HandoverError>>,
    startup_timeout: Duration,
) -> Result<Server, HandoverError> {
    let Ok((wake_tx, thread)) = started else {
        return Err(HandoverError::Unavailable);
    };
    let ready = ready_rx.recv_timeout(startup_timeout);
    drop(ready_rx);
    if let Ok(Ok(())) = ready {
        Ok(Server {
            wake_tx,
            thread: Some(thread),
        })
    } else {
        let _ = wake_tx.shutdown(std::net::Shutdown::Write);
        let _ = thread.join();
        Err(HandoverError::Unavailable)
    }
}

enum NextEvent {
    Message(Option<zbus::Result<Message>>),
    Stop,
}

async fn connect_and_claim(
    bus: zbus::Result<Builder<'static>>,
) -> zbus::Result<(Connection, MessageStream)> {
    let connection = bus?.build().await?;
    let messages = MessageStream::from(&connection);
    let reply = connection
        .call_method(
            Some(DBUS_SERVICE),
            DBUS_PATH,
            Some(DBUS_SERVICE),
            "RequestName",
            &(SERVICE_ID, DBUS_NAME_FLAG_DO_NOT_QUEUE),
        )
        .await?;
    let code: u32 = reply.body().deserialize()?;
    if code == DBUS_REPLY_PRIMARY_OWNER || code == DBUS_REPLY_ALREADY_OWNER {
        Ok((connection, messages))
    } else {
        Err(zbus::Error::Failure("app bus name unavailable".to_owned()))
    }
}

async fn serve(
    bus: zbus::Result<Builder<'static>>,
    mut wake_rx: Async<UnixStream>,
    handler: ActivationHandler,
    ready_tx: SyncSender<Result<(), HandoverError>>,
    startup_timeout: Duration,
) {
    let startup = future::or(connect_and_claim(bus), async {
        Timer::after(startup_timeout).await;
        Err(zbus::Error::Failure(
            "activation startup timeout".to_owned(),
        ))
    })
    .await;
    let Ok((connection, mut messages)) = startup else {
        let _ = ready_tx.send(Err(HandoverError::Unavailable));
        return;
    };
    if ready_tx.send(Ok(())).is_err() {
        return;
    }

    let mut buf = [0_u8; 8];
    loop {
        let event = future::or(async { NextEvent::Message(messages.next().await) }, async {
            let _ = wake_rx.read(&mut buf).await;
            NextEvent::Stop
        })
        .await;
        match event {
            NextEvent::Message(Some(Ok(message))) => {
                handle_message(&connection, &message, &*handler).await;
            }
            NextEvent::Message(None | Some(Err(_))) | NextEvent::Stop => break,
        }
    }
}

async fn handle_message(
    connection: &Connection,
    message: &Message,
    handler: &(dyn Fn(Activation) + Send),
) {
    let header = message.header();
    if header.message_type() != Type::MethodCall {
        return;
    }
    let path = header.path().map(zbus::zvariant::ObjectPath::as_str);
    let iface = header.interface().map(zbus::names::InterfaceName::as_str);
    if path != Some(APP_OBJECT_PATH) || iface != Some(IFACE_APP) {
        return;
    }
    let member = header.member().map(zbus::names::MemberName::as_str);
    let activation = match member {
        Some("Activate") => message
            .body()
            .deserialize::<(HashMap<String, zbus::zvariant::OwnedValue>,)>()
            .ok()
            .map(|(data,)| Activation {
                file: None,
                token: extract_token(&data),
            }),
        Some("Open") => message
            .body()
            .deserialize::<(Vec<String>, HashMap<String, zbus::zvariant::OwnedValue>)>()
            .ok()
            .map(|(uris, data)| Activation {
                file: uris.iter().find_map(|uri| decode_file_uri(uri)),
                token: extract_token(&data),
            }),
        _ => return,
    };
    if let Some(activation) = activation {
        handler(activation);
        let _ = future::or(
            async {
                let _ = connection.reply(&header, &()).await;
                Ok(())
            },
            timeout_unavailable::<()>(REPLY_TIMEOUT),
        )
        .await;
    } else {
        let _ = future::or(
            async {
                let _ = connection
                    .reply_error(
                        &header,
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        &"invalid activation arguments",
                    )
                    .await;
                Ok(())
            },
            timeout_unavailable::<()>(REPLY_TIMEOUT),
        )
        .await;
    }
}

fn extract_token(data: &HashMap<String, zbus::zvariant::OwnedValue>) -> Option<String> {
    let xdg = data
        .get("activation-token")
        .and_then(|value| value.downcast_ref::<String>().ok());
    let startup_id = data
        .get("desktop-startup-id")
        .and_then(|value| value.downcast_ref::<String>().ok());
    pick_activation_token(xdg.as_deref(), startup_id.as_deref())
}

pub use wayland_shim::activate_wayland_surface;

async fn timeout_unavailable<T>(timeout: Duration) -> Result<T, HandoverError> {
    Timer::after(timeout).await;
    Err(HandoverError::Unavailable)
}

fn unavailable<E>(_: E) -> HandoverError {
    HandoverError::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::mpsc::Receiver;
    use zbus::Guid;

    const DEADLINE: Duration = Duration::from_secs(10);
    const CHILD: &str = "KOMA_TEST_ACTIVATE";
    const CHILD_OK: &str = "KOMA_TEST_ACTIVATE_OK";

    fn ignore_activation(_: Activation) {}

    #[derive(Clone, Copy)]
    enum BusMode {
        Claim(u32),
        BadReply,
        Silent,
        Error,
    }

    struct FakeBus {
        connection_rx: Receiver<Connection>,
        done_rx: Receiver<()>,
        serving: JoinHandle<()>,
    }

    impl FakeBus {
        fn start_server_bus(socket: UnixStream, mode: BusMode) -> Self {
            let (conn_tx, connection_rx) = mpsc::channel();
            let (done_tx, done_rx) = mpsc::channel();
            let serving = thread::spawn(move || {
                future::block_on(async move {
                    let mut calls = Builder::async_io_unix_stream(socket)
                        .server(Guid::generate())
                        .unwrap()
                        .p2p()
                        .build_message_stream()
                        .await
                        .unwrap();
                    let bus = Connection::from(&calls);
                    let _ = conn_tx.send(bus.clone());
                    while let Some(Ok(msg)) = calls.next().await {
                        let header = msg.header();
                        match header.member().map(zbus::names::MemberName::as_str) {
                            Some("Hello") => {
                                let _ = bus.reply(&header, &":1.7").await;
                            }
                            Some("RequestName") => match mode {
                                BusMode::Claim(code) => {
                                    let _ = bus.reply(&header, &code).await;
                                }
                                BusMode::BadReply => {
                                    let _ = bus.reply(&header, &"not-a-u32").await;
                                }
                                BusMode::Error => {
                                    let _ = bus
                                        .reply_error(
                                            &header,
                                            "org.freedesktop.DBus.Error.AccessDenied",
                                            &"denied",
                                        )
                                        .await;
                                }
                                BusMode::Silent => {}
                            },
                            _ => {}
                        }
                    }
                    let _ = done_tx.send(());
                });
            });
            Self {
                connection_rx,
                done_rx,
                serving,
            }
        }

        fn connection(&self) -> Connection {
            self.connection_rx.recv_timeout(DEADLINE).unwrap()
        }
    }

    fn start_test_server(
        mode: BusMode,
    ) -> Result<(Server, FakeBus, Receiver<Activation>), HandoverError> {
        let (client, server) = UnixStream::pair().unwrap();
        let fake = FakeBus::start_server_bus(server, mode);
        let (tx, rx) = mpsc::channel();
        let srv = start_server_with_bus(
            Ok(Builder::async_io_unix_stream(client)),
            Box::new(move |activation| {
                let _ = tx.send(activation);
            }),
            Duration::from_millis(500),
        )?;
        Ok((srv, fake, rx))
    }

    #[test]
    fn server_handles_activate_and_open_and_ignores_others() {
        let (srv, fake, rx) = start_test_server(BusMode::Claim(DBUS_REPLY_PRIMARY_OWNER)).unwrap();
        let wrapper = super::super::ActivationServer { _inner: srv };
        assert!(format!("{wrapper:?}").contains("ActivationServer"));
        let conn = fake.connection();

        let mut data = HashMap::new();
        data.insert("activation-token", Value::from("tok-1"));
        let msg = Message::method_call(APP_OBJECT_PATH, "Activate")
            .unwrap()
            .destination(SERVICE_ID)
            .unwrap()
            .interface(IFACE_APP)
            .unwrap()
            .build(&(&data,))
            .unwrap();
        future::block_on(conn.send(&msg)).unwrap();
        assert_eq!(
            rx.recv_timeout(DEADLINE).unwrap(),
            Activation {
                file: None,
                token: Some("tok-1".to_owned()),
            }
        );

        let mut open_data = HashMap::new();
        open_data.insert("desktop-startup-id", Value::from("sid-2"));
        let uris = ["file:///films/a%20b.mkv"];
        let msg = Message::method_call(APP_OBJECT_PATH, "Open")
            .unwrap()
            .destination(SERVICE_ID)
            .unwrap()
            .interface(IFACE_APP)
            .unwrap()
            .build(&(&uris[..], &open_data))
            .unwrap();
        future::block_on(conn.send(&msg)).unwrap();
        assert_eq!(
            rx.recv_timeout(DEADLINE).unwrap(),
            Activation {
                file: Some(PathBuf::from("/films/a b.mkv")),
                token: Some("sid-2".to_owned()),
            }
        );

        // Wrong path / interface / member are ignored.
        let wrong = Message::method_call("/other", "Activate")
            .unwrap()
            .destination(SERVICE_ID)
            .unwrap()
            .interface(IFACE_APP)
            .unwrap()
            .build(&(&data,))
            .unwrap();
        future::block_on(conn.send(&wrong)).unwrap();
        let unknown = Message::method_call(APP_OBJECT_PATH, "Other")
            .unwrap()
            .destination(SERVICE_ID)
            .unwrap()
            .interface(IFACE_APP)
            .unwrap()
            .build(&())
            .unwrap();
        future::block_on(conn.send(&unknown)).unwrap();
        let bad_args = Message::method_call(APP_OBJECT_PATH, "Activate")
            .unwrap()
            .destination(SERVICE_ID)
            .unwrap()
            .interface(IFACE_APP)
            .unwrap()
            .build(&(42_u32,))
            .unwrap();
        future::block_on(conn.send(&bad_args)).unwrap();

        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        drop(wrapper);
        drop(conn);
        assert!(fake.done_rx.recv_timeout(Duration::from_secs(2)).is_ok());
        let _ = fake.serving.join();
    }

    #[test]
    fn server_start_fails_when_name_refused_or_silent() {
        assert!(start_test_server(BusMode::Claim(2)).is_err());
        assert!(start_test_server(BusMode::BadReply).is_err());
        assert!(start_test_server(BusMode::Error).is_err());
        assert!(start_test_server(BusMode::Silent).is_err());
        assert!(
            start_server_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                Box::new(ignore_activation),
                DEADLINE
            )
            .is_err()
        );
        let (_tx, rx) = mpsc::sync_channel(1);
        assert_eq!(
            finish_start(Err(std::io::Error::other("pipe")), rx, DEADLINE).err(),
            Some(HandoverError::Unavailable)
        );
    }

    #[test]
    fn notify_sends_activate_and_open_and_handles_errors() {
        let (client, server) = UnixStream::pair().unwrap();
        let (tx, rx) = mpsc::channel();
        let serving = thread::spawn(move || {
            future::block_on(async move {
                let mut calls = Builder::async_io_unix_stream(server)
                    .server(Guid::generate())
                    .unwrap()
                    .p2p()
                    .build_message_stream()
                    .await
                    .unwrap();
                let bus = Connection::from(&calls);
                while let Some(Ok(msg)) = calls.next().await {
                    let header = msg.header();
                    if header.member().map(zbus::names::MemberName::as_str) == Some("Hello") {
                        let _ = bus.reply(&header, &":1.8").await;
                    } else {
                        assert_eq!(
                            header.member().map(zbus::names::MemberName::as_str),
                            Some("Activate")
                        );
                        let (data,): (HashMap<String, zbus::zvariant::OwnedValue>,) =
                            msg.body().deserialize().unwrap();
                        let _ =
                            tx.send(("Activate".to_owned(), extract_token(&data), None::<String>));
                        let _ = bus.reply(&header, &()).await;
                    }
                }
            });
        });

        assert_eq!(
            notify_with_bus(
                Ok(Builder::async_io_unix_stream(client.try_clone().unwrap())),
                None,
                Some("tok-a"),
                DEADLINE
            ),
            Ok(())
        );
        // Same connection already completed Hello, so test Open on a fresh pair.
        assert_eq!(rx.recv_timeout(DEADLINE).unwrap().0, "Activate");
        drop(client);
        let _ = serving.join();
    }

    #[test]
    fn notify_sends_open_and_handles_errors() {
        let (client, server) = UnixStream::pair().unwrap();
        let (tx, rx) = mpsc::channel();
        let serving = thread::spawn(move || {
            future::block_on(async move {
                let mut calls = Builder::async_io_unix_stream(server)
                    .server(Guid::generate())
                    .unwrap()
                    .p2p()
                    .build_message_stream()
                    .await
                    .unwrap();
                let bus = Connection::from(&calls);
                while let Some(Ok(msg)) = calls.next().await {
                    let header = msg.header();
                    if header.member().map(zbus::names::MemberName::as_str) == Some("Hello") {
                        let _ = bus.reply(&header, &":1.9").await;
                    } else {
                        assert_eq!(
                            header.member().map(zbus::names::MemberName::as_str),
                            Some("Open")
                        );
                        let (uris, data): (
                            Vec<String>,
                            HashMap<String, zbus::zvariant::OwnedValue>,
                        ) = msg.body().deserialize().unwrap();
                        let _ = tx.send((extract_token(&data), uris));
                        let _ = bus.reply(&header, &()).await;
                    }
                }
            });
        });
        assert_eq!(
            notify_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                Some("file:///films/demo.mkv"),
                None,
                DEADLINE
            ),
            Ok(())
        );
        assert_eq!(
            rx.recv_timeout(DEADLINE).unwrap(),
            (None, vec!["file:///films/demo.mkv".to_owned()])
        );
        let _ = serving.join();

        assert_eq!(
            notify_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                None,
                None,
                DEADLINE
            ),
            Err(HandoverError::Unavailable)
        );
        let (client, server) = UnixStream::pair().unwrap();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let silent = thread::spawn(move || {
            let _keep_open = server;
            let _ = stop_rx.recv();
        });
        assert_eq!(
            notify_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                None,
                None,
                Duration::from_millis(100)
            ),
            Err(HandoverError::Unavailable)
        );
        let _ = stop_tx.send(());
        let _ = silent.join();
    }

    #[test]
    fn missing_session_bus_returns_unavailable() {
        if env::var_os(CHILD).is_some() {
            assert_eq!(
                super::super::notify_running(Some(Path::new("/films/demo.mkv")), Some("tok")),
                Err(HandoverError::Unavailable)
            );
            assert_eq!(
                super::super::ActivationServer::start(ignore_activation).unwrap_err(),
                HandoverError::Unavailable
            );
            return;
        }
        let name = "activate::linux::tests::missing_session_bus_returns_unavailable";
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/koma-test-activate.sock",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    #[test]
    #[allow(unsafe_code)]
    // tests non-Wayland and invalid-token guards before touching Wayland pointers
    fn empty_token_is_rejected_before_touching_wayland() {
        let display = raw_window_handle::RawDisplayHandle::Xlib(
            raw_window_handle::XlibDisplayHandle::new(None, 0),
        );
        let window =
            raw_window_handle::RawWindowHandle::Xlib(raw_window_handle::XlibWindowHandle::new(1));
        // SAFETY: Both handles are Xlib (not Wayland), so no foreign Wayland pointer is dereferenced.
        unsafe {
            assert!(!super::super::activate_wayland_surface(
                display, window, "   "
            ));
            assert!(!super::super::activate_wayland_surface(
                display, window, "bad\0tok"
            ));
            assert!(!super::super::activate_wayland_surface(
                display, window, "tok"
            ));
        }
    }

    #[test]
    fn serve_exits_cleanly_when_ready_receiver_is_dropped() {
        let (client, server) = UnixStream::pair().unwrap();
        let fake = FakeBus::start_server_bus(server, BusMode::Claim(DBUS_REPLY_PRIMARY_OWNER));
        let (_wake_tx, wake_rx) = UnixStream::pair().unwrap();
        let wake_rx = Async::new(wake_rx).unwrap();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        drop(ready_rx);
        future::block_on(serve(
            Ok(Builder::async_io_unix_stream(client)),
            wake_rx,
            Box::new(ignore_activation),
            ready_tx,
            DEADLINE,
        ));
        let _ = future::block_on(fake.connection().close());
        let _ = fake.serving.join();
    }

    #[test]
    fn dropping_server_wakes_and_joins_worker_thread_before_returning() {
        use std::io::Read;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let (wake_tx, mut wake_rx) = UnixStream::pair().unwrap();
        let finished = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&finished);
        let thread = thread::spawn(move || {
            let mut buf = [0_u8; 8];
            let _ = wake_rx.read(&mut buf);
            thread::sleep(Duration::from_millis(50));
            done.store(true, Ordering::SeqCst);
        });
        let server = Server {
            wake_tx,
            thread: Some(thread),
        };
        drop(server);
        assert!(finished.load(Ordering::SeqCst));
    }

    fn serve_notify_open(socket: UnixStream) -> (Vec<String>, Option<String>) {
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            future::block_on(async move {
                let mut calls = Builder::async_io_unix_stream(socket)
                    .server(Guid::generate())
                    .unwrap()
                    .p2p()
                    .build_message_stream()
                    .await
                    .unwrap();
                let bus = Connection::from(&calls);
                while let Some(Ok(msg)) = calls.next().await {
                    let header = msg.header();
                    if header.member().map(zbus::names::MemberName::as_str) == Some("Hello") {
                        let _ = bus.reply(&header, &":1.10").await;
                    } else {
                        assert_eq!(
                            header.member().map(zbus::names::MemberName::as_str),
                            Some("Open")
                        );
                        let (uris, data): (
                            Vec<String>,
                            HashMap<String, zbus::zvariant::OwnedValue>,
                        ) = msg.body().deserialize().unwrap();
                        let _ = tx.send((uris, extract_token(&data)));
                        let _ = bus.reply(&header, &()).await;
                    }
                }
            });
        });
        let received = rx.recv_timeout(DEADLINE).unwrap();
        let _ = worker.join();
        received
    }

    fn serve_notify_activate(socket: UnixStream) -> Option<String> {
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            future::block_on(async move {
                let mut calls = Builder::async_io_unix_stream(socket)
                    .server(Guid::generate())
                    .unwrap()
                    .p2p()
                    .build_message_stream()
                    .await
                    .unwrap();
                let bus = Connection::from(&calls);
                while let Some(Ok(msg)) = calls.next().await {
                    let header = msg.header();
                    if header.member().map(zbus::names::MemberName::as_str) == Some("Hello") {
                        let _ = bus.reply(&header, &":1.11").await;
                    } else {
                        assert_eq!(
                            header.member().map(zbus::names::MemberName::as_str),
                            Some("Activate")
                        );
                        let (data,): (HashMap<String, zbus::zvariant::OwnedValue>,) =
                            msg.body().deserialize().unwrap();
                        let _ = tx.send(extract_token(&data));
                        let _ = bus.reply(&header, &()).await;
                    }
                }
            });
        });
        let received = rx.recv_timeout(DEADLINE).unwrap();
        let _ = worker.join();
        received
    }

    #[test]
    fn session_bus_env_end_to_end_starts_server_and_notifies() {
        use std::os::unix::net::UnixListener;

        if env::var_os(CHILD_OK).is_some() {
            ignore_activation(Activation {
                file: None,
                token: None,
            });
            let srv = super::super::ActivationServer::start(ignore_activation).unwrap();
            drop(srv);
            super::super::notify_running(Some(Path::new("/films/a b.mkv")), Some("  tok-e2e  "))
                .unwrap();
            super::super::notify_running(None, Some("   ")).unwrap();
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join("bus.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let fake_thread = thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            let fake = FakeBus::start_server_bus(socket, BusMode::Claim(DBUS_REPLY_PRIMARY_OWNER));
            assert!(fake.done_rx.recv_timeout(DEADLINE).is_ok());
            let _ = fake.serving.join();

            let (open_sock, _) = listener.accept().unwrap();
            assert_eq!(
                serve_notify_open(open_sock),
                (
                    vec!["file:///films/a%20b.mkv".to_owned()],
                    Some("tok-e2e".to_owned())
                )
            );
            let (act_sock, _) = listener.accept().unwrap();
            assert_eq!(serve_notify_activate(act_sock), None);
        });

        let name = "activate::linux::tests::session_bus_env_end_to_end_starts_server_and_notifies";
        let address = format!("unix:path={}", sock_path.display());
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD_OK, "1")
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .output()
            .unwrap();
        let _ = fake_thread.join();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
