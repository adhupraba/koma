//! Linux sleep inhibition via the XDG Desktop Portal Inhibit interface (ADR-0061).
//!
//! Specification:
//! <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Inhibit.html>
//! (checked 2026-12-25).

use std::collections::HashMap;
use std::time::Duration;

use async_io::Timer;
use futures_lite::future;
use zbus::Connection;
use zbus::connection::Builder;
use zbus::zvariant::{OwnedObjectPath, Value};

use super::{SleepError, SleepGuard};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE_INHIBIT: &str = "org.freedesktop.portal.Inhibit";
const IFACE_REQUEST: &str = "org.freedesktop.portal.Request";
/// Portal Inhibit flags: Suspend (4) | Idle (8).
const INHIBIT_PLAYBACK: u32 = 12;
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(2);

struct LinuxGuard {
    connection: Connection,
    request_handle: OwnedObjectPath,
    release_timeout: Duration,
}

impl SleepGuard for LinuxGuard {
    fn release(&mut self) {
        if close_with_timeout(&self.connection, &self.request_handle, self.release_timeout).is_err()
        {
            tracing::debug!("portal sleep inhibition release failed");
        }
    }
}

fn close_with_timeout(
    connection: &Connection,
    request_handle: &OwnedObjectPath,
    timeout: Duration,
) -> Result<(), SleepError> {
    future::block_on(future::or(
        close_request(connection, request_handle),
        timeout_close(timeout),
    ))
}

pub(crate) fn acquire(reason: &str) -> Result<Box<dyn SleepGuard>, SleepError> {
    acquire_with_bus(Builder::session(), reason, CALL_TIMEOUT, RELEASE_TIMEOUT)
}

fn acquire_with_bus(
    bus: zbus::Result<Builder<'_>>,
    reason: &str,
    call_timeout: Duration,
    release_timeout: Duration,
) -> Result<Box<dyn SleepGuard>, SleepError> {
    let result = future::block_on(future::or(
        inhibit(bus, reason),
        timeout_acquire(call_timeout),
    ));
    match result {
        Ok((connection, request_handle)) => Ok(Box::new(LinuxGuard {
            connection,
            request_handle,
            release_timeout,
        })),
        Err(err) => {
            tracing::debug!("portal sleep inhibition is unavailable");
            Err(err)
        }
    }
}

async fn inhibit(
    bus: zbus::Result<Builder<'_>>,
    reason: &str,
) -> Result<(Connection, OwnedObjectPath), SleepError> {
    let connection = bus
        .map_err(unavailable)?
        .build()
        .await
        .map_err(unavailable)?;
    let options: HashMap<&str, Value<'_>> = HashMap::from([("reason", Value::from(reason))]);
    let reply = connection
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE_INHIBIT),
            "Inhibit",
            &("", INHIBIT_PLAYBACK, options),
        )
        .await
        .map_err(unavailable)?;
    let request_handle: OwnedObjectPath = reply.body().deserialize().map_err(unavailable)?;
    Ok((connection, request_handle))
}

async fn close_request(
    connection: &Connection,
    request_handle: &OwnedObjectPath,
) -> Result<(), SleepError> {
    connection
        .call_method(
            Some(SERVICE),
            request_handle.as_ref(),
            Some(IFACE_REQUEST),
            "Close",
            &(),
        )
        .await
        .map(|_| ())
        .map_err(unavailable)
}

async fn timeout_acquire(timeout: Duration) -> Result<(Connection, OwnedObjectPath), SleepError> {
    Timer::after(timeout).await;
    Err(SleepError::Unavailable)
}

async fn timeout_close(timeout: Duration) -> Result<(), SleepError> {
    Timer::after(timeout).await;
    Err(SleepError::Unavailable)
}

fn unavailable<E>(_: E) -> SleepError {
    SleepError::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::StreamExt;
    use std::env;
    use std::os::unix::net::UnixStream;
    use std::process::Command;
    use std::sync::mpsc::{self, Receiver};
    use std::thread::{self, JoinHandle};
    use zbus::Guid;
    use zbus::message::Message;
    use zbus::zvariant::OwnedValue;

    const DEADLINE: Duration = Duration::from_secs(10);
    const REQUEST_PATH: &str = "/org/freedesktop/portal/desktop/request/1_42/koma";
    const CHILD: &str = "KOMA_TEST_SLEEP_INHIBIT";

    #[derive(Clone, Copy)]
    enum InhibitMode {
        Ok,
        Error,
        BadType,
        Silent,
    }

    #[derive(Clone, Copy)]
    enum CloseMode {
        Ok,
        Error,
        Silent,
    }

    struct FakePortal {
        serving: JoinHandle<()>,
    }

    fn build_inhibit_reply(
        header: &zbus::message::Header<'_>,
        mode: InhibitMode,
    ) -> Option<Message> {
        match mode {
            InhibitMode::Ok => {
                let path = OwnedObjectPath::try_from(REQUEST_PATH).unwrap();
                Some(
                    Message::method_return(header)
                        .unwrap()
                        .build(&path)
                        .unwrap(),
                )
            }
            InhibitMode::Error => Some(
                Message::error(header, "org.freedesktop.DBus.Error.Failed")
                    .unwrap()
                    .build(&"denied")
                    .unwrap(),
            ),
            InhibitMode::BadType => Some(
                Message::method_return(header)
                    .unwrap()
                    .build(&"not-an-object-path")
                    .unwrap(),
            ),
            InhibitMode::Silent => None,
        }
    }

    fn build_close_reply(header: &zbus::message::Header<'_>, mode: CloseMode) -> Option<Message> {
        match mode {
            CloseMode::Ok => Some(Message::method_return(header).unwrap().build(&()).unwrap()),
            CloseMode::Error => Some(
                Message::error(header, "org.freedesktop.DBus.Error.Failed")
                    .unwrap()
                    .build(&"failed")
                    .unwrap(),
            ),
            CloseMode::Silent => None,
        }
    }

    impl FakePortal {
        fn start(
            socket: UnixStream,
            inhibit_mode: InhibitMode,
            close_mode: CloseMode,
        ) -> (Self, Receiver<(String, u32, String)>, Receiver<String>) {
            let (inhibit_tx, inhibit_rx) = mpsc::channel();
            let (close_tx, close_rx) = mpsc::channel();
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
                    while let Some(Ok(msg)) = calls.next().await {
                        let header = msg.header();
                        let member = header.member().map(zbus::names::MemberName::as_str);
                        match member {
                            Some("Hello") => {
                                let reply = Message::method_return(&header)
                                    .unwrap()
                                    .build(&":1.42")
                                    .unwrap();
                                let _ = bus.send(&reply).await;
                            }
                            Some("Inhibit") => {
                                assert_eq!(
                                    header.destination().map(zbus::names::BusName::as_str),
                                    Some(SERVICE)
                                );
                                assert_eq!(
                                    header.path().map(zbus::zvariant::ObjectPath::as_str),
                                    Some(PATH)
                                );
                                assert_eq!(
                                    header.interface().map(zbus::names::InterfaceName::as_str),
                                    Some(IFACE_INHIBIT)
                                );
                                let (window, flags, opts): (
                                    String,
                                    u32,
                                    HashMap<String, OwnedValue>,
                                ) = msg.body().deserialize().unwrap();
                                let reason = opts
                                    .get("reason")
                                    .unwrap()
                                    .downcast_ref::<&str>()
                                    .unwrap()
                                    .to_owned();
                                let _ = inhibit_tx.send((window, flags, reason));
                                if let Some(reply) = build_inhibit_reply(&header, inhibit_mode) {
                                    let _ = bus.send(&reply).await;
                                }
                            }
                            _ => {
                                assert_eq!(member, Some("Close"));
                                assert_eq!(
                                    header.destination().map(zbus::names::BusName::as_str),
                                    Some(SERVICE)
                                );
                                assert_eq!(
                                    header.interface().map(zbus::names::InterfaceName::as_str),
                                    Some(IFACE_REQUEST)
                                );
                                let path = header
                                    .path()
                                    .map(zbus::zvariant::ObjectPath::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                let _ = close_tx.send(path);
                                if let Some(reply) = build_close_reply(&header, close_mode) {
                                    let _ = bus.send(&reply).await;
                                }
                            }
                        }
                    }
                });
            });
            (Self { serving }, inhibit_rx, close_rx)
        }

        fn join(self) {
            let _ = self.serving.join();
        }
    }

    #[test]
    fn acquires_portal_inhibit_and_closes_request_on_drop() {
        let (client, server) = UnixStream::pair().unwrap();
        let (portal, inhibit_rx, close_rx) =
            FakePortal::start(server, InhibitMode::Ok, CloseMode::Ok);
        let guard = super::super::SleepInhibit::from_guard_result(acquire_with_bus(
            Ok(Builder::async_io_unix_stream(client)),
            "Playing video",
            DEADLINE,
            DEADLINE,
        ))
        .unwrap();
        let (window, flags, reason) = inhibit_rx.recv_timeout(DEADLINE).unwrap();
        assert_eq!(window, "");
        assert_eq!(flags, INHIBIT_PLAYBACK);
        assert_eq!(flags, 12);
        assert_eq!(reason, "Playing video");

        drop(guard);
        let closed_path = close_rx.recv_timeout(DEADLINE).unwrap();
        assert_eq!(closed_path, REQUEST_PATH);
        portal.join();
    }

    #[test]
    fn handles_inhibit_errors_bad_reply_and_timeouts() {
        assert_eq!(
            acquire_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                "Playing video",
                DEADLINE,
                DEADLINE,
            )
            .err(),
            Some(SleepError::Unavailable)
        );

        for mode in [InhibitMode::Error, InhibitMode::BadType] {
            let (client, server) = UnixStream::pair().unwrap();
            let (portal, _inhibit_rx, _close_rx) = FakePortal::start(server, mode, CloseMode::Ok);
            assert_eq!(
                acquire_with_bus(
                    Ok(Builder::async_io_unix_stream(client)),
                    "Playing video",
                    DEADLINE,
                    DEADLINE,
                )
                .err(),
                Some(SleepError::Unavailable)
            );
            portal.join();
        }

        let (client, server) = UnixStream::pair().unwrap();
        let (portal, inhibit_rx, _close_rx) =
            FakePortal::start(server, InhibitMode::Silent, CloseMode::Ok);
        assert_eq!(
            acquire_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                "Playing video",
                Duration::from_millis(200),
                DEADLINE,
            )
            .err(),
            Some(SleepError::Unavailable)
        );
        let _ = inhibit_rx.recv_timeout(DEADLINE).unwrap();
        portal.join();
    }

    #[test]
    fn drop_tolerates_close_error_and_timeout() {
        for (mode, timeout) in [
            (CloseMode::Error, DEADLINE),
            (CloseMode::Silent, Duration::from_millis(200)),
        ] {
            let (client, server) = UnixStream::pair().unwrap();
            let (portal, inhibit_rx, close_rx) = FakePortal::start(server, InhibitMode::Ok, mode);
            let (connection, request_handle) = future::block_on(inhibit(
                Ok(Builder::async_io_unix_stream(client)),
                "Playing video",
            ))
            .unwrap();
            let _ = inhibit_rx.recv_timeout(DEADLINE).unwrap();
            assert_eq!(
                close_with_timeout(&connection, &request_handle, timeout),
                Err(SleepError::Unavailable)
            );
            assert_eq!(close_rx.recv_timeout(DEADLINE).unwrap(), REQUEST_PATH);
            drop(connection);
            portal.join();
        }

        let (client, server) = UnixStream::pair().unwrap();
        let (portal, inhibit_rx, close_rx) =
            FakePortal::start(server, InhibitMode::Ok, CloseMode::Error);
        let guard = super::super::SleepInhibit::from_guard_result(acquire_with_bus(
            Ok(Builder::async_io_unix_stream(client)),
            "Playing video",
            DEADLINE,
            DEADLINE,
        ))
        .unwrap();
        let _ = inhibit_rx.recv_timeout(DEADLINE).unwrap();
        drop(guard);
        assert_eq!(close_rx.recv_timeout(DEADLINE).unwrap(), REQUEST_PATH);
        portal.join();
    }

    #[test]
    fn acquire_with_missing_session_bus_returns_unavailable() {
        if env::var_os(CHILD).is_some() {
            assert_eq!(
                super::super::SleepInhibit::acquire("Playing video").err(),
                Some(SleepError::Unavailable)
            );
            return;
        }
        let name = "sleep::linux::tests::acquire_with_missing_session_bus_returns_unavailable";
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/koma-test-inhibit.sock",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
