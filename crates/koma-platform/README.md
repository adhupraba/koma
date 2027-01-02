# koma-platform

Operating system integration that neither Slint nor winit provides
([ADR-0019](../../docs/adr/0019-workspace-and-crate-boundaries.md)). It reads two settings of the Linux desktop (the
order of the window buttons per [ADR-0020](../../docs/adr/0020-window-chrome-and-resizing.md) and reduced motion per
[ADR-0016](../../docs/adr/0016-motion-system.md)) and provides cross-platform OS credential storage with an in-memory
session-only fallback ([ADR-0029](../../docs/adr/0029-network-tls-and-credentials.md)). It also provides a single-instance process lock, OS media keys / now-playing controls (MPRIS2 over `zbus 5` on Linux;
`Unsupported` stubs on Windows and macOS), sleep inhibition (XDG Desktop Portal Inhibit on Linux; `Unsupported` stubs on
Windows and macOS), file-manager reveal (`org.freedesktop.FileManager1` on Linux; `Unsupported` stubs on Windows and
macOS), and folder dialogs (`org.freedesktop.portal.FileChooser` on Linux; `Unsupported` stubs on Windows and macOS per
D27) until those machines are available. On Windows and macOS the window code (tasks 18 and 19 of the
[step 7 plan](../../docs/superpowers/plans/2026-12-23-phase1-step7-koma-ui.md)) also waits for those machines.

## Public API
- `SERVICE_ID` — fixed application identifier (`io.github.adhupraba.koma`, [ADR-0023](../../docs/adr/0023-release-signing-readiness.md)) used as the service name in OS credential stores.
- `AppDirs { data, cache, logs, crashes }`, `DirsError` — where Koma keeps its files, named by `SERVICE_ID`:
  `locate()` for this computer and `resolve(system, var, home)` with the inputs passed in. Linux follows the XDG base
  directories (logs and crashes under `XDG_STATE_HOME`), Windows keeps all four under `%LOCALAPPDATA%`, macOS uses
  `~/Library`. A variable or a home folder without a root is not used. Nothing is created, and `Debug` shows no path.
- `create_private(folder)` — creates a folder with its missing parents; on Unix those that it makes are for their user
  alone (0700). `InstanceLock::acquire` uses it.
- `StorageMode` — `Persistent` (OS credential store) or `SessionOnly` (in-memory fallback).
- `CredentialError` — static, redacted error variants (`InvalidKey`, `InvalidSecret`, `Rejected`, `TooLong`, `Unavailable`, `Backend`).
- `CredentialStore` — `open()`, `session_only()`, `mode()`, `set(key, secret)`, `get(key)`, `delete(key)`. On Linux, `open()` synchronously connects to D-Bus Secret Service (call off the UI thread). On Windows and macOS, the native store constructors return `Ok` lazily and unavailability surfaces on the first `set`, `get`, or `delete`.
- `LOCK_FILE_NAME`, `InstanceError`, `InstanceLock::acquire(dir)` — exclusive non-blocking process lock (`std::fs::File::try_lock()` on `koma.lock`) with redacted `Debug` and static errors, held before opening `user.db` and `library.db`.
- `MPRIS_BUS_NAME`, `MPRIS_OBJECT_PATH`, `DISPLAY_NAME`, `PlaybackStatus`, `NowPlaying`, `MediaCommand`, `MediaControlsError`, `MediaControls` — OS media keys and now-playing controls. Linux exposes MPRIS2 directly over Koma's existing `zbus 5` dependency; Windows and macOS return `Err(MediaControlsError::Unsupported)` until native SMTC and `MPNowPlayingInfoCenter` adapters are tested on those machines. `CanPlay`, `CanPause` and `CanSeek` are true only while the status is not `Stopped`, and are told in the same `PropertiesChanged` as the status that changes them; `CanGoNext` and `CanGoPrevious` are false until there is a queue; `CanControl` is always true.
- `APP_OBJECT_PATH`, `Activation`, `HandoverError`, `launch_activation_token()`, `pick_activation_token(xdg, startup_id)`, `resolve_launch_path(file, cwd)`, `notify_running(file, token)`, `ActivationServer::start(handler)`, `unsafe fn activate_wayland_surface(display, window, token)` (Linux) — second-launch single-instance hand-over and window activation. Linux uses `org.freedesktop.Application` over `zbus 5` (thread `koma-activate`) and `xdg_activation_v1` in `activate::wayland_shim` (one of the two `unsafe` modules of `koma-platform`, ADR-0019); Windows and macOS return `Err(HandoverError::Unsupported)`.
- `Presentations`, `Presented` (Linux) — when each frame of a window was shown, from Wayland's `wp_presentation` (V-26); only the `perf` example of `koma-app` uses it. `Presentations::new(window)` is `None` without Wayland or without the protocol and keeps the window; `request(frame)` before the frame is presented, `take()` for the answers so far, which never waits: winit reads the socket.
- `AlertError`, `show_error(title, body) -> Result<(), AlertError>` — native modal error dialog (ADR-0028, `docs/platforms.md`). Linux tries `zenity`, `kdialog`, then `xmessage` in order (`Err(AlertError::Unavailable)` if none runs); Windows and macOS return `Err(AlertError::Unsupported)` stubs until native adapters are built on those machines.
- `SleepError`, `SleepInhibit::acquire(reason)` — RAII sleep and idle inhibition guard released on drop. Linux calls `org.freedesktop.portal.Inhibit.Inhibit("", 12, {"reason": reason})` and closes the returned request handle on drop (`zbus 5`); Windows and macOS return `Err(SleepError::Unsupported)`. Call and drop off the UI thread.
- `RevealError`, `reveal_in_file_manager(path)` — validates an absolute, NUL-free existing path and reveals it in the file manager with redacted errors and logs. Linux calls `org.freedesktop.FileManager1.ShowItems(&[uri], "")` with RFC 3986 percent-encoding over `zbus 5`; Windows and macOS return `Err(RevealError::Unsupported)`. Call off the UI thread.
- `CAN_PICK_FOLDERS`, `PickError`, `pick_folder(title)` — opens the system folder dialog off the UI thread and returns `Ok(None)` when cancelled, with static redacted errors and logs. Linux calls `org.freedesktop.portal.FileChooser.OpenFile` (`directory: true`) over `zbus 5`, subscribing to `Request::Response` before the call, accepting the returned request handle, timing out the call after 5 s, and waiting for the user with no limit; Windows and macOS return `Err(PickError::Unsupported)` (D27).
- `linux::watch(report)` — starts a thread that reads the settings and calls `report` there: once at the start and again
  after each change that Koma cares about.
- `linux::DesktopSettings` — `button_layout`, the input for `koma_ui::chrome::button_order`, and `reduced_motion`. `None`
  means that the desktop does not say.

## Invariants
- The caller never waits: the bus, the portal and `report` all run on the watching thread. `report` hands the settings to
  the UI thread, for example with `slint::Weak::upgrade_in_event_loop`. Until the first report the settings are unknown,
  and the first report may take as long as the desktop needs to start the portal (at most 25 s to connect and ask for
  the changes, then at most 25 s for the settings).
- Whatever goes wrong (no session bus, no portal, an error, no answer in time, a value of another type) gives "unknown",
  never an error or a guess. Changes are followed all the same, unless there is no bus, it does not
  answer in time or it refuses to send them; the thread then ends.
- Motion is reduced when GNOME's `enable-animations` is off or the shared `reduced-motion` setting asks for it.
- Otherwise the thread lives as long as the connection to the bus. It never connects again. `watch` is called once, at
  the start of the program.
- Files that only one system compiles are named `linux.rs`, `windows.rs` or `macos.rs` and declared below the matching
  `cfg(target_os)`, so that the mutation gate leaves them out on the others (`cargo xtask check-os-files`,
  [ADR-0061](../../docs/adr/0061-mutants-of-other-systems-left-out.md)).
- `unsafe` is allowed only in `src/activate/wayland_shim.rs` and `src/presentation/wayland_shim.rs` (`#![deny(unsafe_code)]` at crate root, `#[allow(unsafe_code)]` on the two shims only, ADR-0019) to wrap winit's live foreign Wayland display and surface handles.

## Facts (checked 2026-12-23; credentials, media, sleep and reveal checked 2026-12-25)
- Sleep inhibition on Linux uses the XDG Desktop Portal
  ([`org.freedesktop.portal.Inhibit`](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Inhibit.html))
  with flags `12` (`Suspend | Idle`) over a dedicated `zbus::Connection` and releases via `org.freedesktop.portal.Request.Close()`
  on drop; dropping the dedicated connection also ends the inhibition if `Close()` fails or times out.
- File-manager reveal on Linux uses
  [`org.freedesktop.FileManager1.ShowItems`](https://www.freedesktop.org/wiki/Specifications/file-manager-interface/).
  Flatpak allows `org.freedesktop.portal.*` automatically, whereas `org.freedesktop.FileManager1` requires
  `--talk-name=org.freedesktop.FileManager1` in `packaging/flatpak/io.github.adhupraba.koma.yml` once `finish-args:` are
  added in step 11.
- Credentials use `keyring-core` 1.1.1 with per-OS stores from the `keyring` 4.2.0 ecosystem (all `MIT OR Apache-2.0`):
  `zbus-secret-service-keyring-store` 1.0.1 (`crypto-rust`, uses `zbus` 5 matching Slint, no `tokio`),
  `windows-native-keyring-store` 1.1.0 (`windows-sys` 0.61.2), and `apple-native-keyring-store` 1.0.3 (`keychain`).
  Flatpak Secret portal access remains tracked as V-42.
- `souvlaki` 0.9.3 (MIT) was evaluated on 2026-12-25 and rejected (V-38 closed): its Linux `use_zbus` backend calls
  `.unwrap()` on the D-Bus service loop and duration conversion, its Windows backend calls `config.hwnd.expect(...)`,
  and its macOS backend depends on legacy `objc` 0.2.7 rather than `objc2`. Linux therefore speaks MPRIS2
  ([specification](https://specifications.freedesktop.org/mpris-spec/latest/)) directly over `zbus` 5.
- The settings portal's `ReadAll` takes a list of groups and returns their settings in one call, and `SettingChanged`
  tells each change ([portal documentation](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html)).
  `ReadAll` avoids the choice between `ReadOne` (version 2 of the portal) and the deprecated `Read`.
- The group `org.freedesktop.appearance` is the same on all desktops. It has `reduced-motion` (1 asks for it), and also
  `button-placement`, two lists of buttons, which Koma does not read yet (V-111). Groups such as `org.gnome.desktop.*` are
  the desktop's own.
- Flatpak lets every application talk to `org.freedesktop.portal.*`, without a permission in the manifest
  ([Flatpak documentation](https://docs.flatpak.org/en/latest/sandbox-permissions.html)). Not tried yet (V-23, V-25).
- `zbus` 5.19.3 or later 5.x (MIT; 5.19.1 fixed RUSTSEC-2026-0724, 2026-12-28, 5.19.2 pulls in `zvariant` 5.15.2 for its memory/panic advisory, 2026-12-29, and 5.19.3 fixes the service deadlock of RUSTSEC-2026-0752, 2027-01-01), `async-io` 2.6.0 and `futures-lite` 2.7.0 (both Apache-2.0 or MIT) are direct dependencies on
  Linux; they were in the tree already through Slint's winit backend. `zbus` 5 brings `zvariant`, `zbus_names` and
  `zvariant_derive`, which are reported as unmaintained because they were merged into `zbus` 6 (RUSTSEC-2026-0370, -0371
  and -0372, no vulnerability). `deny.toml` ignores them until Slint moves to `zbus` 6; this crate must then move with it,
  or the program holds two copies.
- The `method_timeout` of `zbus` covers only method calls. Connecting and the greeting (`Hello`) in `Builder::build` have
  no limit, so `linux.rs` puts its own limit around the whole subscription and another around `ReadAll` (tested with a bus
  that stays silent and a portal that does).

## How to test
`cargo test -p koma-platform`. The tests are their own message bus with a fake portal, over a socket pair. They need no
`dbus-daemon` and never touch the session's bus: the test of `watch` itself starts the test program again with
`DBUS_SESSION_BUS_ADDRESS` set to a socket of its own. A test in which the client gives up on the bus uses a bus that has
written its words before the client starts: the fake bus greets on another thread, so on a busy machine a short patience
could end in the middle of its greeting (`BrokenPipe`, 2026-12-24). Credential tests run on all three operating systems
using an in-memory fake store and a non-mutating `CredentialStore::open()` smoke test.

The tests switch on `bus-impl` of `zbus`, which `koma-features` does not have
([ADR-0055](../../docs/adr/0055-shared-test-build.md)): a test build of this crate alone compiles `zbus` again (about 8 s
on the development laptop), and one of `koma-viewer` alone `uuid` and `zbus`. Listing it there would make every other
crate's test build compile `zbus`.
