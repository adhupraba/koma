use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{
    DISPLAY_NAME, MPRIS_BUS_NAME, MPRIS_OBJECT_PATH, MediaBackend, MediaControls,
    MediaControlsError, NowPlaying, PlaybackStatus, SanitizedNowPlaying, duration_to_micros,
    sanitize_art_url,
};

#[derive(Default)]
struct FakeLog {
    playbacks: Vec<PlaybackStatus>,
    metadata: Vec<SanitizedNowPlaying>,
    positions: Vec<i64>,
}

#[derive(Default)]
struct FakeBackend {
    log: Arc<Mutex<FakeLog>>,
    fail: Option<MediaControlsError>,
}

impl MediaBackend for FakeBackend {
    fn set_playback(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError> {
        if let Some(err) = self.fail {
            return Err(err);
        }
        self.log.lock().unwrap().playbacks.push(status);
        Ok(())
    }

    fn set_metadata(&mut self, metadata: &SanitizedNowPlaying) -> Result<(), MediaControlsError> {
        if let Some(err) = self.fail {
            return Err(err);
        }
        self.log.lock().unwrap().metadata.push(metadata.clone());
        Ok(())
    }

    fn set_position(&mut self, position_us: i64) -> Result<(), MediaControlsError> {
        if let Some(err) = self.fail {
            return Err(err);
        }
        self.log.lock().unwrap().positions.push(position_us);
        Ok(())
    }
}

#[test]
fn deduplicates_updates_sanitizes_urls_and_redacts_debug() {
    assert_eq!(
        MPRIS_BUS_NAME,
        "org.mpris.MediaPlayer2.io.github.adhupraba.koma"
    );
    assert_eq!(MPRIS_OBJECT_PATH, "/org/mpris/MediaPlayer2");
    assert_eq!(DISPLAY_NAME, "Koma");

    let controls =
        MediaControls::from_backend_result(Ok(Box::new(FakeBackend::default()))).unwrap();
    assert_eq!(
        format!("{controls:?}"),
        "MediaControls { status: Stopped, has_metadata: false, .. }"
    );
    assert_eq!(
        MediaControls::from_backend_result(Err(MediaControlsError::Unsupported)).unwrap_err(),
        MediaControlsError::Unsupported
    );

    let log = Arc::new(Mutex::new(FakeLog::default()));
    let mut controls = MediaControls::with_backend(Box::new(FakeBackend {
        log: Arc::clone(&log),
        fail: None,
    }));
    assert_eq!(controls.set_playback(PlaybackStatus::Stopped), Ok(()));
    assert_eq!(controls.set_playback(PlaybackStatus::Playing), Ok(()));
    assert_eq!(controls.set_playback(PlaybackStatus::Playing), Ok(()));
    assert_eq!(controls.set_playback(PlaybackStatus::Paused), Ok(()));

    let item = NowPlaying {
        title: Some("Glass Harbour".to_owned()),
        subtitle: Some("Alice Director".to_owned()),
        album: Some("Season 1".to_owned()),
        art_url: Some("https://cdn.example.invalid/poster.jpg".to_owned()),
        duration: Some(Duration::from_secs(90)),
    };
    let item_dbg = format!("{item:?}");
    assert!(item_dbg.contains("has_title: true"));
    assert!(item_dbg.contains("has_subtitle: true"));
    assert!(item_dbg.contains("has_album: true"));
    assert!(item_dbg.contains("has_art_url: true"));
    for secret in ["Glass Harbour", "Alice Director", "Season 1", "cdn.example"] {
        assert!(!item_dbg.contains(secret), "leaked {secret} in {item_dbg}");
    }

    assert_eq!(controls.set_metadata(&item), Ok(()));
    assert_eq!(controls.set_metadata(&item), Ok(()));
    assert_eq!(controls.set_position(Duration::from_secs(12)), Ok(()));
    assert_eq!(controls.set_position(Duration::MAX), Ok(()));

    let recorded = log.lock().unwrap();
    assert_eq!(
        recorded.playbacks,
        vec![PlaybackStatus::Playing, PlaybackStatus::Paused]
    );
    assert!(
        recorded.metadata
            == vec![SanitizedNowPlaying {
                title: Some("Glass Harbour".to_owned()),
                subtitle: Some("Alice Director".to_owned()),
                album: Some("Season 1".to_owned()),
                art_url: Some("https://cdn.example.invalid/poster.jpg".to_owned()),
                duration_us: Some(90_000_000),
            }]
    );
    assert_eq!(recorded.positions, vec![12_000_000, i64::MAX]);
    drop(recorded);

    let controls_dbg = format!("{controls:?}");
    assert!(controls_dbg.contains("Paused"));
    assert!(controls_dbg.contains("has_metadata: true"));
    assert!(!controls_dbg.contains("Glass Harbour"));
    assert!(!controls_dbg.contains("cdn.example"));
}

#[test]
fn helpers_and_error_messages_behave_safely() {
    assert_eq!(duration_to_micros(Duration::from_millis(1500)), 1_500_000);
    assert_eq!(duration_to_micros(Duration::MAX), i64::MAX);

    assert_eq!(
        sanitize_art_url("  file:///tmp/poster.png  "),
        Some("file:///tmp/poster.png".to_owned())
    );
    assert_eq!(
        sanitize_art_url("https://cdn.example.invalid/a.jpg"),
        Some("https://cdn.example.invalid/a.jpg".to_owned())
    );
    for rejected in [
        "",
        "file://",
        "https://",
        "http://cdn.example.invalid/a.jpg",
        "javascript:alert(1)",
        "https://cdn.example.invalid/a\nb.jpg",
    ] {
        assert_eq!(sanitize_art_url(rejected), None, "{rejected:?}");
    }

    for (err, expected) in [
        (
            MediaControlsError::Unsupported,
            "operating system media controls are not supported on this platform yet",
        ),
        (
            MediaControlsError::Unavailable,
            "operating system media controls are unavailable",
        ),
        (
            MediaControlsError::Disconnected,
            "operating system media controls disconnected",
        ),
    ] {
        assert_eq!(err.to_string(), expected);
    }

    let mut failing = MediaControls::with_backend(Box::new(FakeBackend {
        fail: Some(MediaControlsError::Disconnected),
        ..FakeBackend::default()
    }));
    assert_eq!(
        failing.set_playback(PlaybackStatus::Playing),
        Err(MediaControlsError::Disconnected)
    );
    assert_eq!(
        failing.set_metadata(&NowPlaying::default()),
        Err(MediaControlsError::Disconnected)
    );
    assert_eq!(
        failing.set_position(Duration::ZERO),
        Err(MediaControlsError::Disconnected)
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn start_returns_unsupported_on_windows_and_macos() {
    fn ignore(_: super::MediaCommand) {}
    ignore(super::MediaCommand::Play);
    assert_eq!(
        MediaControls::start(ignore).unwrap_err(),
        MediaControlsError::Unsupported
    );
}
