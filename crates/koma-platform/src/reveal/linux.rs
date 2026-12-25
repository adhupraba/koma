//! Linux file-manager reveal via `org.freedesktop.FileManager1` (ADR-0061).
//!
//! Specification: <https://www.freedesktop.org/wiki/Specifications/file-manager-interface/>
//! (checked 2026-12-25).

use std::path::Path;
use std::time::Duration;

use async_io::Timer;
use futures_lite::future;
use zbus::connection::Builder;

use super::RevealError;

const SERVICE: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";
const IFACE: &str = "org.freedesktop.FileManager1";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) fn reveal(path: &Path) -> Result<(), RevealError> {
    reveal_with_bus(Builder::session(), path, CALL_TIMEOUT)
}

fn reveal_with_bus(
    bus: zbus::Result<Builder<'_>>,
    path: &Path,
    timeout: Duration,
) -> Result<(), RevealError> {
    let uri = path_to_file_uri(path);
    let result = future::block_on(future::or(show_items(bus, &uri), timeout_reveal(timeout)));
    if result.is_err() {
        tracing::debug!("file manager reveal service is unavailable");
    }
    result
}

async fn show_items(bus: zbus::Result<Builder<'_>>, uri: &str) -> Result<(), RevealError> {
    let connection = bus
        .map_err(unavailable)?
        .build()
        .await
        .map_err(unavailable)?;
    let uris = [uri];
    connection
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "ShowItems",
            &(&uris[..], ""),
        )
        .await
        .map(|_| ())
        .map_err(unavailable)
}

async fn timeout_reveal(timeout: Duration) -> Result<(), RevealError> {
    Timer::after(timeout).await;
    Err(RevealError::Unavailable)
}

fn path_to_file_uri(path: &Path) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut uri = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if is_unreserved_or_slash(byte) {
            uri.push(char::from(byte));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[usize::from(byte >> 4)]));
            uri.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    uri
}

fn is_unreserved_or_slash(byte: u8) -> bool {
    matches!(
        byte,
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/'
    )
}

fn unavailable<E>(_: E) -> RevealError {
    RevealError::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_lite::StreamExt;
    use std::env;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::net::UnixStream;
    use std::process::Command;
    use std::sync::mpsc::{self, Receiver};
    use std::thread::{self, JoinHandle};
    use zbus::Guid;
    use zbus::connection::Connection;
    use zbus::message::Message;

    const DEADLINE: Duration = Duration::from_secs(10);
    const CHILD: &str = "KOMA_TEST_REVEAL";

    #[derive(Clone, Copy)]
    enum ReplyMode {
        Ok,
        Error,
        Silent,
    }

    struct FakeFileManager {
        serving: JoinHandle<()>,
    }

    impl FakeFileManager {
        fn start(socket: UnixStream, mode: ReplyMode) -> (Self, Receiver<(Vec<String>, String)>) {
            let (tx, rx) = mpsc::channel();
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
                        if member == Some("Hello") {
                            let reply = Message::method_return(&header)
                                .unwrap()
                                .build(&":1.42")
                                .unwrap();
                            let _ = bus.send(&reply).await;
                        } else {
                            assert_eq!(member, Some("ShowItems"));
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
                                Some(IFACE)
                            );
                            let payload: (Vec<String>, String) = msg.body().deserialize().unwrap();
                            let _ = tx.send(payload);
                            let reply = match mode {
                                ReplyMode::Ok => Some(
                                    Message::method_return(&header).unwrap().build(&()).unwrap(),
                                ),
                                ReplyMode::Error => Some(
                                    Message::error(&header, "org.freedesktop.DBus.Error.Failed")
                                        .unwrap()
                                        .build(&"unavailable")
                                        .unwrap(),
                                ),
                                ReplyMode::Silent => None,
                            };
                            if let Some(msg) = reply {
                                let _ = bus.send(&msg).await;
                            }
                        }
                    }
                });
            });
            (Self { serving }, rx)
        }

        fn join(self) {
            let _ = self.serving.join();
        }
    }

    #[test]
    fn encodes_file_uris_safely() {
        assert_eq!(
            path_to_file_uri(Path::new("/AZaz09-._~/film.mkv")),
            "file:///AZaz09-._~/film.mkv"
        );
        assert_eq!(
            path_to_file_uri(Path::new("/media/Glass Harbour #1?100%/café.mkv")),
            "file:///media/Glass%20Harbour%20%231%3F100%25/caf%C3%A9.mkv"
        );
        let raw = OsStr::from_bytes(b"/\xFF\x0A\x80");
        assert_eq!(path_to_file_uri(Path::new(raw)), "file:///%FF%0A%80");
    }

    #[test]
    fn sends_show_items_with_encoded_uri() {
        let (client, server) = UnixStream::pair().unwrap();
        let (fm, rx) = FakeFileManager::start(server, ReplyMode::Ok);
        let path = Path::new("/media/Sample Film #1.mkv");
        assert_eq!(
            reveal_with_bus(Ok(Builder::async_io_unix_stream(client)), path, DEADLINE),
            Ok(())
        );
        let (uris, startup_id) = rx.recv_timeout(DEADLINE).unwrap();
        assert_eq!(uris, vec!["file:///media/Sample%20Film%20%231.mkv"]);
        assert_eq!(startup_id, "");
        fm.join();
    }

    #[test]
    fn handles_bus_error_service_error_and_timeout() {
        let path = Path::new("/media/sample.mkv");
        assert_eq!(
            reveal_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                path,
                DEADLINE
            ),
            Err(RevealError::Unavailable)
        );

        let (client, server) = UnixStream::pair().unwrap();
        let (fm, _rx) = FakeFileManager::start(server, ReplyMode::Error);
        assert_eq!(
            reveal_with_bus(Ok(Builder::async_io_unix_stream(client)), path, DEADLINE),
            Err(RevealError::Unavailable)
        );
        fm.join();

        let (client, server) = UnixStream::pair().unwrap();
        let (fm, rx) = FakeFileManager::start(server, ReplyMode::Silent);
        assert_eq!(
            reveal_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                path,
                Duration::from_millis(200)
            ),
            Err(RevealError::Unavailable)
        );
        let _ = rx.recv_timeout(DEADLINE).unwrap();
        fm.join();
    }

    #[test]
    fn reveal_with_missing_session_bus_returns_unavailable() {
        if env::var_os(CHILD).is_some() {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("sample.mkv");
            fs::write(&file, b"ok").unwrap();
            assert_eq!(
                super::super::reveal_in_file_manager(&file),
                Err(RevealError::Unavailable)
            );
            return;
        }
        let name = "reveal::linux::tests::reveal_with_missing_session_bus_returns_unavailable";
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/koma-test-reveal.sock",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
