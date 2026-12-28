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
    assert_eq!(pick_activation_token(Some(""), Some("")), None);
    assert_eq!(pick_activation_token(None, None), None);
}

#[test]
fn resolves_relative_and_absolute_launch_paths() {
    let abs = Path::new("/media/film.mkv");
    assert_eq!(resolve_launch_path(abs, Some(Path::new("/work"))), abs);
    let rel = Path::new("sub/film.mkv");
    assert_eq!(
        resolve_launch_path(rel, Some(Path::new("/work"))),
        PathBuf::from("/work/sub/film.mkv")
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

#[test]
fn launch_activation_token_reads_environment_without_panicking() {
    let _ = launch_activation_token();
}

#[cfg(not(target_os = "linux"))]
#[test]
fn unsupported_platforms_return_unsupported() {
    assert_eq!(notify_running(None, None), Err(HandoverError::Unsupported));
    assert_eq!(
        ActivationServer::start(|_| {}).unwrap_err(),
        HandoverError::Unsupported
    );
}
