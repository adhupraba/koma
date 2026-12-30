//! Linux folder chooser via the XDG Desktop Portal `FileChooser` interface (D27, ADR-0061).
//!
//! Specification:
//! <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileChooser.html>
//! (checked 2026-12-31).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_io::Timer;
use futures_lite::{StreamExt, future};
use zbus::connection::Builder;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MessageStream};

use super::PickError;

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
#[cfg(test)]
const IFACE_REQUEST: &str = "org.freedesktop.portal.Request";
const RESPONSE_RULE: &str = "type='signal',sender='org.freedesktop.portal.Desktop',\
    interface='org.freedesktop.portal.Request',member='Response'";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_OK: u32 = 0;
const RESPONSE_CANCELLED: u32 = 1;

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn pick(title: &str) -> Result<Option<PathBuf>, PickError> {
    let token = format!(
        "koma_pick_{}_{}",
        std::process::id(),
        NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
    );
    pick_with_bus(Builder::session(), title, &token, CALL_TIMEOUT)
}

fn pick_with_bus(
    bus: zbus::Result<Builder<'_>>,
    title: &str,
    token: &str,
    call_timeout: Duration,
) -> Result<Option<PathBuf>, PickError> {
    let result = future::block_on(async move {
        let (connection, mut responses, handle) =
            future::or(open_request(bus, title, token), timeout_call(call_timeout)).await?;
        // Wait for the user's answer with no timeout; keep the connection alive until it arrives.
        let outcome = wait_for_response(&mut responses, &handle).await;
        drop(responses);
        drop(connection);
        outcome
    });
    if result.is_err() {
        tracing::debug!("portal folder dialog is unavailable");
    }
    result
}

async fn open_request(
    bus: zbus::Result<Builder<'_>>,
    title: &str,
    token: &str,
) -> Result<(Connection, MessageStream, OwnedObjectPath), PickError> {
    let connection = bus
        .map_err(unavailable)?
        .build()
        .await
        .map_err(unavailable)?;
    // Subscribe before calling OpenFile so a fast Response emitted before the reply is buffered.
    let responses = MessageStream::for_match_rule(RESPONSE_RULE, &connection, None)
        .await
        .map_err(unavailable)?;
    let options: HashMap<&str, Value<'_>> = HashMap::from([
        ("handle_token", Value::from(token)),
        ("directory", Value::from(true)),
    ]);
    let reply = connection
        .call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE_CHOOSER),
            "OpenFile",
            &("", title, options),
        )
        .await
        .map_err(unavailable)?;
    let handle: OwnedObjectPath = reply.body().deserialize().map_err(unavailable)?;
    Ok((connection, responses, handle))
}

async fn wait_for_response(
    responses: &mut MessageStream,
    handle: &OwnedObjectPath,
) -> Result<Option<PathBuf>, PickError> {
    while let Some(Ok(message)) = responses.next().await {
        let header = message.header();
        if header.path() != Some(handle) {
            continue;
        }
        let (code, results): (u32, HashMap<String, OwnedValue>) =
            message.body().deserialize().map_err(unavailable)?;
        return match code {
            RESPONSE_CANCELLED => Ok(None),
            RESPONSE_OK => {
                let uris = results.get("uris").ok_or(PickError::Unavailable)?;
                let list: Vec<String> = uris.clone().try_into().map_err(unavailable)?;
                let first = list.first().ok_or(PickError::Unavailable)?;
                file_uri_to_path(first)
                    .map(Some)
                    .ok_or(PickError::Unavailable)
            }
            _ => Err(PickError::Unavailable),
        };
    }
    Err(PickError::Unavailable)
}

async fn timeout_call(
    timeout: Duration,
) -> Result<(Connection, MessageStream, OwnedObjectPath), PickError> {
    Timer::after(timeout).await;
    Err(PickError::Unavailable)
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let encoded = if let Some(path) = rest.strip_prefix('/') {
        path
    } else {
        rest.strip_prefix("localhost/")?
    };
    let mut bytes = Vec::with_capacity(encoded.len() + 1);
    bytes.push(b'/');
    let raw = encoded.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        let byte = if raw[i] == b'%' {
            let hi = hex_value(*raw.get(i + 1)?)?;
            let lo = hex_value(*raw.get(i + 2)?)?;
            i += 3;
            (hi << 4) | lo
        } else {
            i += 1;
            raw[i - 1]
        };
        if byte == 0 {
            return None;
        }
        bytes.push(byte);
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn unavailable<E>(_: E) -> PickError {
    PickError::Unavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::os::unix::net::UnixStream;
    use std::process::Command;
    use std::sync::mpsc::{self, Receiver};
    use std::thread::{self, JoinHandle};
    use zbus::Guid;
    use zbus::message::Message;
    use zbus::zvariant::Structure;

    const DEADLINE: Duration = Duration::from_secs(10);
    const CHILD: &str = "KOMA_TEST_PICK_FOLDER";
    const RETURNED_HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_42/actual_token";
    const OTHER_HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_42/other_token";

    #[derive(Clone)]
    enum PortalMode {
        Respond {
            code: u32,
            uris: Vec<String>,
            before_reply: bool,
            unrelated_first: bool,
        },
        MissingUris,
        BadUriType,
        BadBody,
        MatchError,
        OpenError,
        BadHandleType,
        SilentOpen,
        DropAfterOpen,
    }

    struct OpenCall {
        parent: String,
        title: String,
        directory: bool,
        token: String,
    }

    struct FakePortal {
        serving: JoinHandle<()>,
    }

    async fn send_response(
        bus: &Connection,
        handle: &str,
        code: u32,
        uris: Option<Vec<String>>,
        bad_uri_type: bool,
    ) {
        let mut results: HashMap<&str, Value<'_>> = HashMap::new();
        if let Some(list) = uris {
            results.insert("uris", Value::from(list));
        } else if bad_uri_type {
            results.insert("uris", Value::from(42_u32));
        }
        let body = Structure::from((code, results));
        let _ = bus
            .emit_signal(None::<&str>, handle, IFACE_REQUEST, "Response", &body)
            .await;
    }

    impl FakePortal {
        fn start(socket: UnixStream, mode: PortalMode) -> (Self, Receiver<OpenCall>) {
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
                        match member {
                            Some("Hello") => {
                                let reply = Message::method_return(&header)
                                    .unwrap()
                                    .build(&":1.42")
                                    .unwrap();
                                let _ = bus.send(&reply).await;
                            }
                            Some("AddMatch") => {
                                let rule: String = msg.body().deserialize().unwrap();
                                assert_eq!(rule, RESPONSE_RULE);
                                let reply = if matches!(mode, PortalMode::MatchError) {
                                    Message::error(&header, "org.freedesktop.DBus.Error.Failed")
                                        .unwrap()
                                        .build(&"denied")
                                        .unwrap()
                                } else {
                                    Message::method_return(&header).unwrap().build(&()).unwrap()
                                };
                                let _ = bus.send(&reply).await;
                                if matches!(mode, PortalMode::MatchError) {
                                    break;
                                }
                            }
                            _ => {
                                assert_eq!(member, Some("OpenFile"));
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
                                    Some(IFACE_CHOOSER)
                                );
                                let (parent, title, opts): (
                                    String,
                                    String,
                                    HashMap<String, OwnedValue>,
                                ) = msg.body().deserialize().unwrap();
                                let directory = opts
                                    .get("directory")
                                    .unwrap()
                                    .downcast_ref::<bool>()
                                    .unwrap();
                                let token = opts
                                    .get("handle_token")
                                    .unwrap()
                                    .downcast_ref::<&str>()
                                    .unwrap()
                                    .to_owned();
                                let _ = tx.send(OpenCall {
                                    parent,
                                    title,
                                    directory,
                                    token,
                                });
                                handle_open(&bus, &header, &mode).await;
                                if !matches!(mode, PortalMode::SilentOpen) {
                                    break;
                                }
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

    async fn handle_open(bus: &Connection, header: &zbus::message::Header<'_>, mode: &PortalMode) {
        let handle = OwnedObjectPath::try_from(RETURNED_HANDLE).unwrap();
        match mode {
            PortalMode::OpenError => {
                let err = Message::error(header, "org.freedesktop.DBus.Error.Failed")
                    .unwrap()
                    .build(&"failed")
                    .unwrap();
                let _ = bus.send(&err).await;
            }
            PortalMode::BadHandleType => {
                let reply = Message::method_return(header)
                    .unwrap()
                    .build(&"not-a-path")
                    .unwrap();
                let _ = bus.send(&reply).await;
            }
            PortalMode::SilentOpen | PortalMode::MatchError => {}
            PortalMode::DropAfterOpen => {
                let reply = Message::method_return(header)
                    .unwrap()
                    .build(&handle)
                    .unwrap();
                let _ = bus.send(&reply).await;
            }
            PortalMode::Respond {
                code,
                uris,
                before_reply,
                unrelated_first,
            } => {
                if *before_reply {
                    send_response(bus, RETURNED_HANDLE, *code, Some(uris.clone()), false).await;
                }
                let reply = Message::method_return(header)
                    .unwrap()
                    .build(&handle)
                    .unwrap();
                let _ = bus.send(&reply).await;
                if *unrelated_first {
                    send_response(bus, OTHER_HANDLE, RESPONSE_CANCELLED, None, false).await;
                }
                if !*before_reply {
                    send_response(bus, RETURNED_HANDLE, *code, Some(uris.clone()), false).await;
                }
            }
            PortalMode::MissingUris | PortalMode::BadUriType => {
                let reply = Message::method_return(header)
                    .unwrap()
                    .build(&handle)
                    .unwrap();
                let _ = bus.send(&reply).await;
                let bad_type = matches!(mode, PortalMode::BadUriType);
                send_response(bus, RETURNED_HANDLE, RESPONSE_OK, None, bad_type).await;
            }
            PortalMode::BadBody => {
                let reply = Message::method_return(header)
                    .unwrap()
                    .build(&handle)
                    .unwrap();
                let _ = bus.send(&reply).await;
                let _ = bus
                    .emit_signal(
                        None::<&str>,
                        RETURNED_HANDLE,
                        IFACE_REQUEST,
                        "Response",
                        &"not-a-response",
                    )
                    .await;
            }
        }
    }

    fn run_mode(mode: PortalMode) -> (Result<Option<PathBuf>, PickError>, Option<OpenCall>) {
        let (client, server) = UnixStream::pair().unwrap();
        let (portal, rx) = FakePortal::start(server, mode);
        let res = pick_with_bus(
            Ok(Builder::async_io_unix_stream(client)),
            "Choose folder",
            "requested_token",
            DEADLINE,
        );
        let call = rx.try_recv().ok();
        portal.join();
        (res, call)
    }

    #[test]
    fn a_chosen_folder_is_returned() {
        let (res, call) = run_mode(PortalMode::Respond {
            code: RESPONSE_OK,
            uris: vec!["file:///media/Films".to_owned()],
            before_reply: false,
            unrelated_first: false,
        });
        assert_eq!(res, Ok(Some(PathBuf::from("/media/Films"))));
        let call = call.unwrap();
        assert_eq!(call.parent, "");
        assert_eq!(call.title, "Choose folder");
        assert!(call.directory);
        assert_eq!(call.token, "requested_token");
    }

    #[test]
    fn a_cancelled_dialog_is_no_error() {
        let (res, _) = run_mode(PortalMode::Respond {
            code: RESPONSE_CANCELLED,
            uris: Vec::new(),
            before_reply: false,
            unrelated_first: false,
        });
        assert_eq!(res, Ok(None));
    }

    #[test]
    fn an_answer_before_the_reply_is_not_lost() {
        // Also verifies that a returned handle differing from the token works and unrelated handles are skipped.
        let (res, _) = run_mode(PortalMode::Respond {
            code: RESPONSE_OK,
            uris: vec!["file:///media/Early".to_owned()],
            before_reply: true,
            unrelated_first: false,
        });
        assert_eq!(res, Ok(Some(PathBuf::from("/media/Early"))));

        let (res, _) = run_mode(PortalMode::Respond {
            code: RESPONSE_OK,
            uris: vec!["file:///media/AfterOther".to_owned()],
            before_reply: false,
            unrelated_first: true,
        });
        assert_eq!(res, Ok(Some(PathBuf::from("/media/AfterOther"))));
    }

    #[test]
    fn a_path_with_escapes_is_read() {
        assert_eq!(
            file_uri_to_path("file:///media/My%20Films%20%231/caf%C3%A9"),
            Some(PathBuf::from("/media/My Films #1/café"))
        );
        assert_eq!(
            file_uri_to_path("file://localhost/tmp/a%20b"),
            Some(PathBuf::from("/tmp/a b"))
        );
        assert_eq!(
            file_uri_to_path("file:///tmp/%aa%bb%cc"),
            Some(PathBuf::from(OsString::from_vec(
                b"/tmp/\xaa\xbb\xcc".to_vec()
            )))
        );
        let (res, _) = run_mode(PortalMode::Respond {
            code: RESPONSE_OK,
            uris: vec!["file:///media/My%20Films%20%231/caf%C3%A9".to_owned()],
            before_reply: false,
            unrelated_first: false,
        });
        assert_eq!(res, Ok(Some(PathBuf::from("/media/My Films #1/café"))));
    }

    #[test]
    fn an_address_that_is_no_file_is_refused() {
        for bad in [
            "https://example.com/films",
            "smb://server/share",
            "file://remote/dir",
            "file:///tmp/%ZZ",
            "file:///tmp/%",
            "file:///tmp/%2",
            "file:///tmp/%2Z",
            "file:///tmp/a%00b",
            "file:///tmp/a%GGb",
        ] {
            assert_eq!(file_uri_to_path(bad), None, "{bad}");
        }
        let (res, _) = run_mode(PortalMode::Respond {
            code: RESPONSE_OK,
            uris: vec!["smb://server/share".to_owned()],
            before_reply: false,
            unrelated_first: false,
        });
        assert_eq!(res, Err(PickError::Unavailable));
    }

    #[test]
    fn no_portal_is_unavailable() {
        assert_eq!(
            pick_with_bus(
                Err(zbus::Error::Failure("no bus".to_owned())),
                "Choose folder",
                "tok",
                DEADLINE,
            ),
            Err(PickError::Unavailable)
        );
        for mode in [
            PortalMode::MatchError,
            PortalMode::OpenError,
            PortalMode::BadHandleType,
            PortalMode::DropAfterOpen,
            PortalMode::MissingUris,
            PortalMode::BadUriType,
            PortalMode::BadBody,
            PortalMode::Respond {
                code: 2,
                uris: Vec::new(),
                before_reply: false,
                unrelated_first: false,
            },
            PortalMode::Respond {
                code: RESPONSE_OK,
                uris: Vec::new(),
                before_reply: false,
                unrelated_first: false,
            },
        ] {
            let (res, _) = run_mode(mode);
            assert_eq!(res, Err(PickError::Unavailable));
        }

        let (client, server) = UnixStream::pair().unwrap();
        let (portal, rx) = FakePortal::start(server, PortalMode::SilentOpen);
        assert_eq!(
            pick_with_bus(
                Ok(Builder::async_io_unix_stream(client)),
                "Choose folder",
                "tok",
                Duration::from_millis(200),
            ),
            Err(PickError::Unavailable)
        );
        let _ = rx.recv_timeout(DEADLINE).unwrap();
        portal.join();

        if env::var_os(CHILD).is_some() {
            assert_eq!(
                super::super::pick_folder("Choose folder"),
                Err(PickError::Unavailable)
            );
            return;
        }
        let name = "pick_folder::linux::tests::no_portal_is_unavailable";
        let output = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/koma-test-pick.sock",
            )
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
