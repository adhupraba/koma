use super::*;

#[test]
fn debug_redacts_file_and_token() {
    let activation = Activation {
        file: Some(PathBuf::from("/films/Glass Harbour.mkv")),
        token: Some("secret-token-123".to_owned()),
    };
    let debug = format!("{activation:?}");
    assert!(!debug.contains("Glass"));
    assert!(!debug.contains("secret-token-123"));
    assert!(debug.contains("has_file: true"));
    assert!(debug.contains("has_token: true"));

    let empty = Activation {
        file: None,
        token: None,
    };
    let debug = format!("{empty:?}");
    assert!(debug.contains("has_file: false"));
    assert!(debug.contains("has_token: false"));
}

#[test]
fn picks_first_non_empty_activation_token() {
    assert_eq!(
        pick_activation_token(Some("  xdg-1  "), Some("startup-2")),
        Some("xdg-1".to_owned())
    );
    assert_eq!(
        pick_activation_token(Some("   "), Some("startup-2")),
        Some("startup-2".to_owned())
    );
    assert_eq!(
        pick_activation_token(None, Some(" startup-2 ")),
        Some("startup-2".to_owned())
    );
    assert_eq!(
        pick_activation_token(Some("bad\0tok"), Some("good")),
        Some("good".to_owned())
    );
    assert_eq!(pick_activation_token(Some("bad\ntok"), None), None);
    let exact = "a".repeat(MAX_ACTIVATION_TOKEN_BYTES);
    assert_eq!(pick_activation_token(Some(&exact), None), Some(exact));
    let overlong = "a".repeat(MAX_ACTIVATION_TOKEN_BYTES + 1);
    assert_eq!(pick_activation_token(Some(&overlong), None), None);
    assert_eq!(pick_activation_token(Some(""), Some("")), None);
    assert_eq!(pick_activation_token(None, None), None);
}

#[test]
fn resolves_relative_and_absolute_launch_paths() {
    #[cfg(windows)]
    let (abs_str, work_str, expected_joined) =
        (r"C:\media\film.mkv", r"C:\work", r"C:\work\sub/film.mkv");
    #[cfg(not(windows))]
    let (abs_str, work_str, expected_joined) = ("/media/film.mkv", "/work", "/work/sub/film.mkv");
    let abs = Path::new(abs_str);
    assert_eq!(resolve_launch_path(abs, Some(Path::new(work_str))), abs);
    let rel = Path::new("sub/film.mkv");
    assert_eq!(
        resolve_launch_path(rel, Some(Path::new(work_str))),
        PathBuf::from(expected_joined)
    );
    assert_eq!(
        resolve_launch_path(rel, None),
        PathBuf::from("sub/film.mkv")
    );
}

#[test]
fn encodes_and_decodes_file_uris() {
    let path = Path::new("/media/Glass Harbour #1?100%/café.mkv");
    let uri = encode_file_uri(path);
    assert_eq!(
        uri,
        "file:///media/Glass%20Harbour%20%231%3F100%25/caf%C3%A9.mkv"
    );
    assert_eq!(decode_file_uri(&uri).as_deref(), Some(path));
    assert_eq!(
        decode_file_uri("file://localhost/media/a%2fb.mkv"),
        Some(PathBuf::from("/media/a/b.mkv"))
    );
}

#[test]
fn rejects_invalid_file_uris() {
    for bad in [
        "https://example.org/a.mkv",
        "file://remote/a.mkv",
        "file://",
        "file://localhost",
        "file:///a%00.mkv",
        "file:///a%",
        "file:///a%2",
        "file:///a%2.mkv",
        "file:///a%ZZ.mkv",
        "file:///a%2G.mkv",
    ] {
        assert_eq!(decode_file_uri(bad), None, "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn preserves_non_utf8_paths_in_file_uris() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let raw = Path::new(OsStr::from_bytes(b"/\xFF\x80.mkv"));
    let uri = encode_file_uri(raw);
    assert_eq!(uri, "file:///%FF%80.mkv");
    assert_eq!(decode_file_uri(&uri).as_deref(), Some(raw));
}

#[cfg(not(unix))]
#[test]
fn rejects_non_utf8_paths_in_file_uris() {
    assert_eq!(decode_file_uri("file:///%FF%80.mkv"), None);
}

#[test]
fn launch_activation_token_reads_environment() {
    use std::env;
    use std::process::Command;

    const CHILD: &str = "KOMA_TEST_LAUNCH_TOKEN";
    if let Ok(mode) = env::var(CHILD) {
        let expected = (mode == "set").then(|| "xdg-env-tok".to_owned());
        assert_eq!(launch_activation_token(), expected);
        return;
    }

    let name = "activate::tests::launch_activation_token_reads_environment";
    let output_set = Command::new(env::current_exe().unwrap())
        .args([name, "--exact"])
        .env(CHILD, "set")
        .env("XDG_ACTIVATION_TOKEN", "  xdg-env-tok  ")
        .env_remove("DESKTOP_STARTUP_ID")
        .output()
        .unwrap();
    let stdout_set = String::from_utf8_lossy(&output_set.stdout);
    assert!(output_set.status.success(), "{stdout_set}");
    assert!(stdout_set.contains("1 passed"), "{stdout_set}");

    let output_empty = Command::new(env::current_exe().unwrap())
        .args([name, "--exact"])
        .env(CHILD, "empty")
        .env_remove("XDG_ACTIVATION_TOKEN")
        .env_remove("DESKTOP_STARTUP_ID")
        .output()
        .unwrap();
    let stdout_empty = String::from_utf8_lossy(&output_empty.stdout);
    assert!(output_empty.status.success(), "{stdout_empty}");
    assert!(stdout_empty.contains("1 passed"), "{stdout_empty}");
}

#[cfg(not(target_os = "linux"))]
#[test]
fn unsupported_platforms_return_unsupported() {
    fn noop(_: Activation) {}

    noop(Activation {
        file: None,
        token: None,
    });
    assert_eq!(notify_running(None, None), Err(HandoverError::Unsupported));
    assert_eq!(
        ActivationServer::start(noop).unwrap_err(),
        HandoverError::Unsupported
    );
    let server = ActivationServer::from_server_result(Ok(platform::Server)).unwrap();
    assert!(format!("{server:?}").contains("ActivationServer"));
}
