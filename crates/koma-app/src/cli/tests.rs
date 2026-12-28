use tracing::Level;

use super::*;

fn parse_text(args: &[&str]) -> Result<Action, UsageError> {
    parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
}

#[test]
fn nothing_starts_koma_plainly() {
    assert_eq!(parse_text(&[]), Ok(Action::Run(Launch::default())));
}

#[test]
fn options_and_a_file_come_in_any_order() {
    let expected = Launch {
        file: Some("a.mkv".into()),
        safe_mode: true,
        log_level: Some(Level::DEBUG),
    };
    assert_eq!(
        parse_text(&["--safe-mode", "a.mkv", "--log-level", "debug"]),
        Ok(Action::Run(expected))
    );
}

#[test]
fn every_level_has_a_name_and_nothing_else_is_one() {
    for (name, level) in [
        ("error", Level::ERROR),
        ("warn", Level::WARN),
        ("info", Level::INFO),
        ("debug", Level::DEBUG),
        ("trace", Level::TRACE),
    ] {
        let launch = Launch {
            log_level: Some(level),
            ..Launch::default()
        };
        assert_eq!(
            parse_text(&["--log-level", name]),
            Ok(Action::Run(launch)),
            "{name}"
        );
    }
    for args in [
        &["--log-level"][..],
        &["--log-level", "loud"],
        &["--log-level", "3"],
    ] {
        assert_eq!(parse_text(args), Err(UsageError::LogLevel), "{args:?}");
    }
}

#[test]
fn single_actions_stand_alone() {
    assert_eq!(parse_text(&["--version"]), Ok(Action::Version));
    assert_eq!(parse_text(&["--check-runtime"]), Ok(Action::CheckRuntime));
    assert_eq!(parse_text(&["--help"]), Ok(Action::Help));
    assert_eq!(
        parse_text(&["--version", "a.mkv"]),
        Err(UsageError::UnknownOption)
    );
    assert_eq!(
        parse_text(&["a.mkv", "--help"]),
        Err(UsageError::UnknownOption)
    );
}

#[test]
fn what_follows_two_dashes_is_a_file() {
    for name in ["--version", "https://example.org/a.mkv", "--"] {
        let launch = Launch {
            file: Some(name.into()),
            ..Launch::default()
        };
        assert_eq!(parse_text(&["--", name]), Ok(Action::Run(launch)), "{name}");
    }
}

#[test]
fn a_second_file_and_an_unknown_option_are_errors() {
    assert_eq!(parse_text(&["a.mkv", "b.mkv"]), Err(UsageError::TwoFiles));
    assert_eq!(parse_text(&["--play"]), Err(UsageError::UnknownOption));
}

#[test]
fn addresses_are_told_from_files() {
    for address in [
        "https://example.org/a.mkv",
        "smb://server/films",
        "a+b-c.d://x",
    ] {
        assert_eq!(
            parse_text(&[address]),
            Err(UsageError::Address),
            "{address}"
        );
    }
    for file in ["./http://x", "://x", "C:/films/a.mkv"] {
        assert!(matches!(parse_text(&[file]), Ok(Action::Run(_))), "{file}");
    }
}

#[cfg(unix)]
#[test]
fn a_file_name_need_not_be_unicode() {
    use std::os::unix::ffi::OsStringExt;
    let name = OsString::from_vec(b"\xff.mkv".to_vec());
    let launch = Launch {
        file: Some(name.clone().into()),
        ..Launch::default()
    };
    assert_eq!(parse(&[name]), Ok(Action::Run(launch)));
}

#[test]
fn debug_of_a_launch_shows_no_name() {
    let action = parse_text(&["--safe-mode", "/films/Glass Harbour.mkv"]).unwrap();
    let shown = format!("{action:?}");
    assert!(!shown.contains("Glass"), "{shown}");
    assert!(
        shown.contains(".mkv") && shown.contains("safe_mode: true"),
        "{shown}"
    );
}
