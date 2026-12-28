use super::*;

const ID: &str = "io.github.adhupraba.koma";

fn resolve(system: &str, vars: &[(&str, &str)], home: Option<&str>) -> Result<AppDirs, DirsError> {
    let var = |name: &str| {
        vars.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    };
    AppDirs::resolve(system, &var, home.map(PathBuf::from))
}

#[test]
fn linux_uses_the_xdg_folders_and_needs_no_home_then() {
    let vars = [
        ("XDG_DATA_HOME", "/x/data"),
        ("XDG_CACHE_HOME", "/x/cache"),
        ("XDG_STATE_HOME", "/x/state"),
    ];
    let dirs = resolve("linux", &vars, None).unwrap();
    assert_eq!(dirs.data, Path::new("/x/data").join(ID));
    assert_eq!(dirs.cache, Path::new("/x/cache").join(ID));
    assert_eq!(dirs.logs, Path::new("/x/state").join(ID).join("logs"));
    assert_eq!(dirs.crashes, Path::new("/x/state").join(ID).join("crashes"));
}

#[test]
fn linux_ignores_empty_and_relative_xdg_folders() {
    let vars = [
        ("XDG_DATA_HOME", ""),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "./state"),
    ];
    let dirs = resolve("linux", &vars, Some("/home/someone")).unwrap();
    let home = Path::new("/home/someone");
    assert_eq!(dirs.data, home.join(".local/share").join(ID));
    assert_eq!(dirs.cache, home.join(".cache").join(ID));
    assert_eq!(dirs.logs, home.join(".local/state").join(ID).join("logs"));
}

#[test]
fn linux_needs_a_home_for_each_folder_without_a_variable() {
    let all = [
        ("XDG_DATA_HOME", "/x/data"),
        ("XDG_CACHE_HOME", "/x/cache"),
        ("XDG_STATE_HOME", "/x/state"),
    ];
    for missing in 0..all.len() {
        let mut vars = all.to_vec();
        let (name, _) = vars.remove(missing);
        assert_eq!(
            resolve("linux", &vars, None).unwrap_err(),
            DirsError::NoHome,
            "{name}"
        );
    }
}

#[test]
fn windows_keeps_everything_in_the_local_folder() {
    // Rooted on every host: on a Unix one `C:\` is no root.
    let local = "/c/Users/someone/AppData/Local";
    let dirs = resolve("windows", &[("LOCALAPPDATA", local)], None).unwrap();
    let base = Path::new(local).join(ID);
    assert_eq!(dirs.data, base.join("data"));
    assert_eq!(dirs.cache, base.join("cache"));
    assert_eq!(dirs.logs, base.join("logs"));
    assert_eq!(dirs.crashes, base.join("crashes"));
    let home = "/c/Users/someone";
    let expected = Path::new(home).join("AppData").join("Local").join(ID);
    for local in ["", "AppData", "./Local"] {
        let dirs = resolve("windows", &[("LOCALAPPDATA", local)], Some(home)).unwrap();
        assert_eq!(dirs.data, expected.join("data"), "{local}");
    }
}

#[test]
fn macos_uses_the_library_folders() {
    let dirs = resolve(
        "macos",
        &[("XDG_DATA_HOME", "/x/data")],
        Some("/Users/someone"),
    )
    .unwrap();
    let library = Path::new("/Users/someone/Library");
    assert_eq!(dirs.data, library.join("Application Support").join(ID));
    assert_eq!(dirs.cache, library.join("Caches").join(ID));
    assert_eq!(dirs.logs, library.join("Logs").join(ID));
    assert_eq!(dirs.crashes, library.join("Logs").join(ID).join("crashes"));
}

#[test]
fn without_a_home_there_are_no_folders() {
    for system in ["linux", "windows", "macos"] {
        assert_eq!(
            resolve(system, &[], None).unwrap_err(),
            DirsError::NoHome,
            "{system}"
        );
        for home in ["", "someone", "./someone"] {
            assert_eq!(
                resolve(system, &[], Some(home)).unwrap_err(),
                DirsError::NoHome,
                "{system} {home}"
            );
        }
    }
}

#[test]
fn debug_shows_no_path() {
    let dirs = resolve("linux", &[], Some("/home/someone")).unwrap();
    assert_eq!(format!("{dirs:?}"), "AppDirs { .. }");
}

#[test]
fn this_computer_has_folders() {
    let dirs = AppDirs::locate().unwrap();
    assert!(dirs.data.has_root());
    assert!(dirs.data.iter().any(|part| part == ID));
}

#[test]
fn private_folders_are_made_with_their_parents_and_may_exist() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a").join("b");
    create_private(&folder).unwrap();
    create_private(&folder).unwrap();
    assert!(folder.is_dir());
}

#[cfg(unix)]
#[test]
fn private_folders_are_only_for_their_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("a").join("b");
    create_private(&folder).unwrap();
    for made in [&folder, &dir.path().join("a")] {
        let mode = std::fs::metadata(made).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", made.display());
    }
}
