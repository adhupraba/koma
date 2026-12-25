//! The desktop's settings, read through the settings portal, which also works inside Flatpak. The portal is described at
//! <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html> (checked 2026-12-23).

use async_io::Timer;
use futures_lite::{StreamExt, future};
use std::collections::HashMap;
use std::time::Duration;
use std::{io, thread};
use zbus::connection::{Builder, Connection};
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Message, MessageStream};

const SERVICE: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
/// The changes of all settings. The bus itself checks the sender.
const CHANGES: &str = "type='signal',sender='org.freedesktop.portal.Desktop',\
    path='/org/freedesktop/portal/desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged'";

const APPEARANCE: &str = "org.freedesktop.appearance";
const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";
const GNOME_WINDOWS: &str = "org.gnome.desktop.wm.preferences";

/// How long the bus may take to connect and to accept the request for the changes, and then again to start the portal
/// and bring its answer. Nothing waits for it but the watching thread, so it is long: a bus that is given up on is not
/// asked again, and a setting that is given up on stays unknown until it changes.
const PATIENCE: Duration = Duration::from_secs(25);

/// What the desktop asks of its applications. `None` is "unknown": the desktop does not say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopSettings {
    /// The window buttons in GNOME's form, such as `:minimize,maximize,close`: input for `koma_ui::chrome::button_order`.
    pub button_layout: Option<String>,
    /// Whether animations should be off.
    pub reduced_motion: Option<bool>,
}

/// Opens Linux's Secret Service credential store via `zbus` (ADR-0029).
pub(crate) fn credential_store()
-> keyring_core::Result<std::sync::Arc<zbus_secret_service_keyring_store::Store>> {
    zbus_secret_service_keyring_store::Store::new()
}

/// Reads the desktop's settings on a thread of its own and calls `report` there: once when they are read or cannot be,
/// and again after each change. Until the first call they are unknown.
///
/// The thread ends when the session bus is not there, does not answer, refuses to send the changes or closes the
/// connection, else with the program.
///
/// # Errors
/// Fails when the system cannot start a thread.
pub fn watch(report: impl FnMut(DesktopSettings) + Send + 'static) -> io::Result<()> {
    thread::Builder::new()
        .name("desktop-settings".to_owned())
        .spawn(|| future::block_on(follow(Builder::session(), PATIENCE, PATIENCE, report)))
        .map(drop)
}

/// Gives the bus `connecting` to connect and to accept the request for the changes, and then the portal `answering`.
async fn follow(
    bus: zbus::Result<Builder<'_>>,
    connecting: Duration,
    answering: Duration,
    mut report: impl FnMut(DesktopSettings),
) {
    let mut known = Known::default();
    let subscribed = future::or(subscribe(bus), give_up(connecting)).await;
    let (connection, mut changes) = match subscribed {
        Ok(subscribed) => subscribed,
        Err(error) => {
            tracing::debug!(%error, "cannot subscribe to the desktop settings");
            return report(known.settings());
        }
    };
    match future::or(read(&connection), give_up(answering)).await {
        Ok(groups) => {
            for (group, values) in &groups {
                for (key, value) in values {
                    known.set(group, key, value);
                }
            }
        }
        Err(error) => tracing::debug!(%error, "the desktop settings cannot be read"),
    }
    let mut last = known.settings();
    report(last.clone());
    while let Some(Ok(change)) = changes.next().await {
        if let Ok((group, key, value)) = change.body().deserialize::<(&str, &str, Value<'_>)>() {
            known.set(group, key, &value);
        }
        let settings = known.settings();
        if settings != last {
            last = settings;
            report(last.clone());
        }
    }
}

/// Connects and asks for the changes, before the settings are read, so that none is missed in between.
async fn subscribe(bus: zbus::Result<Builder<'_>>) -> zbus::Result<(Connection, MessageStream)> {
    let connection = bus?.build().await?;
    let changes = MessageStream::for_match_rule(CHANGES, &connection, None).await?;
    Ok((connection, changes))
}

/// Fails after `patience`.
async fn give_up<T>(patience: Duration) -> zbus::Result<T> {
    Timer::after(patience).await;
    Err(io::Error::from(io::ErrorKind::TimedOut).into())
}

/// The groups of settings that Koma needs, in one call. A group or a setting that the desktop lacks is missing.
async fn read(
    connection: &Connection,
) -> zbus::Result<HashMap<String, HashMap<String, OwnedValue>>> {
    let groups: &[&str] = &[APPEARANCE, GNOME_INTERFACE, GNOME_WINDOWS];
    let answer: Message = connection
        .call_method(Some(SERVICE), PATH, Some(INTERFACE), "ReadAll", &groups)
        .await?;
    answer.body().deserialize()
}

/// The settings as the portal gives them.
#[derive(Default)]
struct Known {
    button_layout: Option<String>,
    /// GNOME's switch for animations.
    animations: Option<bool>,
    /// The setting that all desktops share: 1 asks for reduced motion.
    reduced_motion: Option<u32>,
}

impl Known {
    /// Takes over a setting that Koma uses; one of another type than expected is unknown.
    fn set(&mut self, group: &str, key: &str, value: &Value<'_>) {
        match (group, key) {
            (GNOME_WINDOWS, "button-layout") => {
                self.button_layout = value.downcast_ref::<String>().ok();
            }
            (GNOME_INTERFACE, "enable-animations") => self.animations = value.downcast_ref().ok(),
            (APPEARANCE, "reduced-motion") => self.reduced_motion = value.downcast_ref().ok(),
            _ => {}
        }
    }

    /// Motion is reduced when either setting asks for it.
    fn settings(&self) -> DesktopSettings {
        let asked = [
            self.animations.map(|on| !on),
            self.reduced_motion.map(|preference| preference == 1),
        ];
        DesktopSettings {
            button_layout: self.button_layout.clone(),
            reduced_motion: asked
                .into_iter()
                .flatten()
                .reduce(|one, other| one || other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::process::Command;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::thread::JoinHandle;
    use zbus::zvariant::Structure;
    use zbus::{Guid, MatchRule};

    type Setting = (&'static str, &'static str, Value<'static>);

    const LAYOUT: &str = "close,minimize:";
    /// Longer than any test needs, so that a fault fails the test instead of blocking it.
    const DEADLINE: Duration = Duration::from_secs(10);
    /// Set for the copy of the test program that calls `watch`.
    const CHILD: &str = "KOMA_TEST_DESKTOP_SETTINGS";

    /// How the fake portal and its bus answer.
    enum Portal {
        Settings(Vec<Setting>),
        OtherType,
        Missing,
        Silent,
        NoChanges,
    }

    /// A private message bus with a settings portal and one client. The tests never use the session's own bus.
    struct Bus {
        connection: Connection,
        serving: JoinHandle<()>,
    }

    impl Bus {
        fn start(socket: UnixStream, portal: Portal) -> Self {
            let calls = Builder::async_io_unix_stream(socket)
                .server(Guid::generate())
                .unwrap()
                .p2p()
                .build_message_stream();
            let calls = future::block_on(calls).unwrap();
            Self {
                connection: Connection::from(&calls),
                serving: thread::spawn(move || future::block_on(serve(calls, portal))),
            }
        }

        fn change(&self, body: impl Into<Structure<'static>>) {
            let body = body.into();
            let signal =
                self.connection
                    .emit_signal(None::<&str>, PATH, INTERFACE, "SettingChanged", &body);
            future::block_on(signal).unwrap();
        }

        fn close(self) {
            future::block_on(self.connection.close()).unwrap();
            self.serving.join().unwrap();
        }
    }

    async fn serve(mut calls: MessageStream, portal: Portal) {
        let bus = Connection::from(&calls);
        while let Some(Ok(call)) = calls.next().await {
            let header = call.header();
            let body = call.body();
            match (header.member().unwrap().as_str(), &portal) {
                ("Hello", _) => bus.reply(&header, &":1.1").await.unwrap(),
                ("AddMatch", Portal::NoChanges) => {
                    let name = "org.freedesktop.DBus.Error.LimitsExceeded";
                    bus.reply_error(&header, name, &"").await.unwrap();
                }
                ("AddMatch", _) => {
                    let rule = MatchRule::try_from(body.deserialize::<&str>().unwrap()).unwrap();
                    assert_eq!(rule, MatchRule::try_from(CHANGES).unwrap());
                    bus.reply(&header, &()).await.unwrap();
                }
                (member, portal) => {
                    assert_eq!(member, "ReadAll");
                    assert_eq!(header.destination().unwrap().as_str(), SERVICE);
                    assert_eq!(header.path().unwrap().as_str(), PATH);
                    assert_eq!(header.interface().unwrap().as_str(), INTERFACE);
                    match portal {
                        Portal::Settings(settings) => {
                            let mut groups = HashMap::new();
                            for asked in body.deserialize::<Vec<&str>>().unwrap() {
                                let values: HashMap<_, _> = settings
                                    .iter()
                                    .filter(|(group, ..)| *group == asked)
                                    .map(|(_, key, value)| (*key, value))
                                    .collect();
                                groups.insert(asked, values);
                            }
                            bus.reply(&header, &groups).await.unwrap();
                        }
                        Portal::OtherType => bus.reply(&header, &7_u32).await.unwrap(),
                        Portal::Missing => {
                            let name = "org.freedesktop.DBus.Error.ServiceUnknown";
                            bus.reply_error(&header, name, &"").await.unwrap();
                        }
                        Portal::Silent | Portal::NoChanges => {}
                    }
                }
            }
        }
    }

    /// Follows the settings of a private bus with this portal.
    struct Desk {
        bus: Bus,
        reports: Receiver<DesktopSettings>,
        following: JoinHandle<()>,
    }

    impl Desk {
        /// Only the portal's answer has a patience to choose. The fake bus greets on another thread than the client's, so
        /// a short patience for connecting could end in the middle of the greeting on a busy machine.
        fn new(portal: Portal, answering: Duration) -> Self {
            let (client, server) = UnixStream::pair().unwrap();
            let (sender, reports) = channel();
            let following = thread::spawn(move || {
                let bus = Ok(Builder::async_io_unix_stream(client));
                future::block_on(follow(bus, DEADLINE, answering, |settings| {
                    sender.send(settings).unwrap();
                }));
            });
            Self {
                bus: Bus::start(server, portal),
                reports,
                following,
            }
        }

        fn next(&self) -> DesktopSettings {
            self.reports.recv_timeout(DEADLINE).unwrap()
        }

        /// Closes the bus, which ends the watching, and says what was reported since.
        fn close(self) -> Vec<DesktopSettings> {
            self.bus.close();
            self.following.join().unwrap();
            self.reports.iter().collect()
        }
    }

    fn settings(button_layout: Option<&str>, reduced_motion: Option<bool>) -> DesktopSettings {
        DesktopSettings {
            button_layout: button_layout.map(str::to_owned),
            reduced_motion,
        }
    }

    fn first_report(portal: Portal) -> DesktopSettings {
        let desk = Desk::new(portal, DEADLINE);
        let first = desk.next();
        assert_eq!(desk.close(), []);
        first
    }

    #[test]
    fn both_settings_are_read() {
        let portal = Portal::Settings(vec![
            (GNOME_WINDOWS, "button-layout", LAYOUT.into()),
            (GNOME_INTERFACE, "enable-animations", false.into()),
        ]);
        assert_eq!(first_report(portal), settings(Some(LAYOUT), Some(true)));
    }

    #[test]
    fn either_setting_reduces_motion() {
        for (animations, preference, reduced) in [
            (None, None, None),
            (Some(true), None, Some(false)),
            (Some(false), None, Some(true)),
            (None, Some(0), Some(false)),
            (None, Some(1), Some(true)),
            (None, Some(2), Some(false)),
            (Some(true), Some(1), Some(true)),
            (Some(false), Some(0), Some(true)),
            (Some(true), Some(0), Some(false)),
        ] {
            let known = Known {
                animations,
                reduced_motion: preference,
                ..Known::default()
            };
            assert_eq!(
                known.settings(),
                settings(None, reduced),
                "{animations:?} {preference:?}"
            );
        }
    }

    #[test]
    fn a_setting_of_another_type_or_group_is_unknown() {
        let portal = Portal::Settings(vec![
            (GNOME_WINDOWS, "button-layout", 1_u32.into()),
            (GNOME_INTERFACE, "enable-animations", "false".into()),
            (GNOME_INTERFACE, "button-layout", LAYOUT.into()),
            (APPEARANCE, "reduced-motion", true.into()),
            (APPEARANCE, "contrast", 1_u32.into()),
        ]);
        assert_eq!(first_report(portal), settings(None, None));
    }

    #[test]
    fn a_portal_that_is_missing_or_wrong_gives_unknown() {
        for portal in [Portal::Missing, Portal::OtherType, Portal::NoChanges] {
            assert_eq!(first_report(portal), settings(None, None));
        }
    }

    #[test]
    fn a_portal_that_does_not_answer_gives_unknown_until_a_change() {
        let desk = Desk::new(Portal::Silent, Duration::from_millis(50));
        assert_eq!(desk.next(), settings(None, None));
        desk.bus
            .change((APPEARANCE, "reduced-motion", Value::from(1_u32)));
        assert_eq!(desk.next(), settings(None, Some(true)));
        assert_eq!(desk.close(), []);
    }

    #[test]
    fn without_a_bus_the_settings_are_unknown() {
        let (client, server) = UnixStream::pair().unwrap();
        drop(server);
        for bus in [
            Builder::address("nonsense"),
            Ok(Builder::async_io_unix_stream(client)),
        ] {
            let mut reports = Vec::new();
            future::block_on(follow(bus, DEADLINE, DEADLINE, |settings| {
                reports.push(settings);
            }));
            assert_eq!(reports, [settings(None, None)]);
        }
    }

    #[test]
    fn a_bus_that_says_nothing_at_all_gives_unknown() {
        assert_gives_up_on_a_bus_that_says("");
    }

    #[test]
    fn a_bus_that_does_not_greet_gives_unknown() {
        // It lets the client in, but never answers its `Hello`.
        let guid = Guid::generate();
        assert_gives_up_on_a_bus_that_says(&format!("OK {guid}\r\nAGREE_UNIX_FD\r\n"));
    }

    /// The bus has said its words before the client starts and does nothing afterwards, so the client may give up at any
    /// moment.
    fn assert_gives_up_on_a_bus_that_says(words: &str) {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(words.as_bytes()).unwrap();
        let (sender, reports) = channel();
        thread::spawn(move || {
            let bus = Ok(Builder::async_io_unix_stream(client));
            let connecting = Duration::from_millis(50);
            future::block_on(follow(bus, connecting, DEADLINE, |settings| {
                sender.send(settings).unwrap();
            }));
        });
        assert_eq!(
            reports.recv_timeout(DEADLINE).unwrap(),
            settings(None, None)
        );
        // The watching has ended: nothing holds the other end of the channel.
        let ended = Err(RecvTimeoutError::Disconnected);
        assert_eq!(reports.recv_timeout(DEADLINE), ended);
    }

    #[test]
    fn changes_are_passed_on() {
        let portal = Portal::Settings(vec![
            (GNOME_WINDOWS, "button-layout", LAYOUT.into()),
            (GNOME_INTERFACE, "enable-animations", true.into()),
        ]);
        let desk = Desk::new(portal, DEADLINE);
        assert_eq!(desk.next(), settings(Some(LAYOUT), Some(false)));
        // Neither a setting that Koma does not use, nor the same value again, nor another message is a change.
        let wallpaper = "org.gnome.desktop.background";
        desk.bus
            .change((wallpaper, "picture-uri", Value::from("file:///a.png")));
        desk.bus
            .change((GNOME_WINDOWS, "button-layout", Value::from(LAYOUT)));
        desk.bus.change(("nonsense",));
        desk.bus
            .change((GNOME_INTERFACE, "enable-animations", Value::from(false)));
        assert_eq!(desk.next(), settings(Some(LAYOUT), Some(true)));
        desk.bus
            .change((GNOME_WINDOWS, "button-layout", Value::from(":close")));
        assert_eq!(desk.next(), settings(Some(":close"), Some(true)));
        assert_eq!(desk.close(), []);
    }

    /// Runs itself again as a program whose session bus is the private one: `watch` finds the bus in the environment,
    /// which a test cannot change for its own process without unsafe code.
    #[test]
    fn watch_reads_the_session_bus_on_a_thread_of_its_own() {
        if env::var_os(CHILD).is_some() {
            let (sender, reports) = channel();
            watch(move |settings| {
                let thread = thread::current().name().map(str::to_owned);
                sender.send((thread, settings)).unwrap();
            })
            .unwrap();
            let expected = settings(Some(LAYOUT), None);
            let thread = Some("desktop-settings".to_owned());
            assert_eq!(reports.recv_timeout(DEADLINE).unwrap(), (thread, expected));
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let socket = folder.path().join("bus");
        let listener = UnixListener::bind(&socket).unwrap();
        // Left running if the child never connects: the test program ends anyway.
        thread::spawn(move || {
            let (client, _) = listener.accept().unwrap();
            let layout = (GNOME_WINDOWS, "button-layout", LAYOUT.into());
            Bus::start(client, Portal::Settings(vec![layout]))
                .serving
                .join()
                .unwrap();
        });
        let name = "linux::tests::watch_reads_the_session_bus_on_a_thread_of_its_own";
        let child = Command::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", socket.display()),
            )
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{output}");
        assert!(output.contains("1 passed"), "{output}");
    }
}
