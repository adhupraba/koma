use std::fs;
use std::path::Path;

use koma_core::{Source, SourceId};

use super::{Refused, check_root};

fn source(id: i64, root: &Path) -> Source {
    Source {
        id: SourceId(id),
        name: "Source".to_owned(),
        root: root.to_str().unwrap().to_owned(),
    }
}

#[test]
fn a_sibling_with_a_longer_name_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let films = dir.path().join("Films");
    let films2 = dir.path().join("Films 2");
    fs::create_dir(&films).unwrap();
    fs::create_dir(&films2).unwrap();
    let expected = fs::canonicalize(&films2)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(check_root(&films2, &[source(1, &films)]), Ok(expected));
}

#[test]
fn the_same_root_as_an_existing_source_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let films = dir.path().join("Films");
    fs::create_dir(&films).unwrap();
    let expected = fs::canonicalize(&films)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        check_root(&films, &[source(1, &films)]),
        Ok(expected.clone())
    );
    #[cfg(unix)]
    {
        let link = dir.path().join("FilmsLink");
        std::os::unix::fs::symlink(&films, &link).unwrap();
        assert_eq!(check_root(&link, &[source(1, &films)]), Ok(expected));
    }
}

#[test]
fn a_folder_inside_or_around_a_source_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("Media");
    let films = parent.join("Films");
    let child = films.join("SciFi");
    fs::create_dir_all(&child).unwrap();
    let existing = [source(7, &films)];

    assert_eq!(
        check_root(&child, &existing),
        Err(Refused::InsideSource(SourceId(7)))
    );
    assert_eq!(
        check_root(&parent, &existing),
        Err(Refused::ContainsSource(SourceId(7)))
    );
    #[cfg(unix)]
    {
        let link_child = dir.path().join("LinkChild");
        let link_parent = dir.path().join("LinkParent");
        std::os::unix::fs::symlink(&child, &link_child).unwrap();
        std::os::unix::fs::symlink(&parent, &link_parent).unwrap();
        assert_eq!(
            check_root(&link_child, &existing),
            Err(Refused::InsideSource(SourceId(7)))
        );
        assert_eq!(
            check_root(&link_parent, &existing),
            Err(Refused::ContainsSource(SourceId(7)))
        );
    }
}

#[test]
fn an_offline_source_still_blocks_nested_paths() {
    let dir = tempfile::tempdir().unwrap();
    let canon_dir = fs::canonicalize(dir.path()).unwrap();
    let missing_root = canon_dir.join("Offline");
    let child = missing_root.join("Action");
    fs::create_dir_all(&child).unwrap();
    // Simulate a source stored at `missing_root` that is temporarily absent: remove `child` first
    // isn't possible while keeping `child` readable, so put the offline source at a child path.
    let offline_child = canon_dir.join("Offline").join("Nested");
    let existing = [source(3, &offline_child)];
    assert_eq!(
        check_root(&missing_root, &existing),
        Err(Refused::ContainsSource(SourceId(3)))
    );
    // And an offline source whose stored root is an ancestor string (canonical dir absent on disk).
    let raw_parent = Path::new("/nonexistent-koma-offline-parent/media");
    assert_eq!(
        check_root(&child, &[source(4, raw_parent)]),
        Ok(fs::canonicalize(&child)
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned())
    );
}

#[test]
fn a_path_that_is_not_unicode_is_refused() {
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad = Path::new(OsStr::from_bytes(b"/tmp/\xFF\xFE"));
        assert_eq!(check_root(bad, &[]), Err(Refused::NotUnicode));

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(OsStr::from_bytes(b"bad_\xFF"));
        let link = dir.path().join("utf8_link");
        fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(check_root(&link, &[]), Err(Refused::NotUnicode));
    }
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        let wide = [u16::from(b'C'), u16::from(b':'), u16::from(b'\\'), 0xD800];
        let bad = OsString::from_wide(&wide);
        assert_eq!(check_root(Path::new(&bad), &[]), Err(Refused::NotUnicode));

        let dir = tempfile::tempdir().unwrap();
        let bad_path = std::path::PathBuf::from(&bad);
        assert_eq!(
            super::check_root_with(dir.path(), &[], &|_| Ok(bad_path.clone())),
            Err(Refused::NotUnicode)
        );
    }
}

#[test]
fn the_whole_system_is_refused() {
    #[cfg(unix)]
    assert_eq!(check_root(Path::new("/"), &[]), Err(Refused::WholeSystem));
    #[cfg(windows)]
    assert_eq!(
        check_root(Path::new(r"C:\"), &[]),
        Err(Refused::WholeSystem)
    );
}

#[test]
fn an_unreadable_or_missing_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("Missing");
    assert_eq!(check_root(&missing, &[]), Err(Refused::NotReadable));

    let file = dir.path().join("film.mkv");
    fs::write(&file, b"ok").unwrap();
    assert_eq!(check_root(&file, &[]), Err(Refused::NotReadable));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("Locked");
        fs::create_dir(&locked).unwrap();
        let mut perms = fs::metadata(&locked).unwrap().permissions();
        perms.set_mode(0o000);
        fs::set_permissions(&locked, perms).unwrap();
        // Skip only if running as root, where chmod 000 stays readable.
        let result = check_root(&locked, &[]);
        let readable_when_locked = fs::read_dir(&locked).is_ok();
        let mut restore = fs::metadata(&locked).unwrap().permissions();
        restore.set_mode(0o700);
        fs::set_permissions(&locked, restore).unwrap();
        if !readable_when_locked {
            assert_eq!(result, Err(Refused::NotReadable));
        }
    }
}

#[test]
fn default_source_name_uses_last_component_or_full_path() {
    assert_eq!(super::default_source_name("/data/Films"), "Films");
    assert_eq!(super::default_source_name("/"), "/");
}
