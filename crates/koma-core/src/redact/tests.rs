// The case is what is tested: a shown extension is in lower case.
#![allow(clippy::case_sensitive_file_extension_comparisons)]

use std::path::Path;

use super::*;
use crate::{SourceId, VPath};

#[test]
fn a_path_shows_its_hash_and_a_known_extension() {
    let path = Path::new("/films/Glass Harbour (2021).mkv");
    assert_eq!(Redacted::path(path).to_string(), "path#1cb98646.mkv");
    assert_eq!(format!("{:?}", Redacted::path(path)), "path#1cb98646.mkv");
}

#[test]
fn an_extension_is_shown_in_lower_case() {
    let shown = Redacted::path(Path::new("/films/Glass Harbour.MKV")).to_string();
    assert!(shown.ends_with(".mkv"), "{shown}");
}

#[test]
fn an_unknown_extension_is_not_shown() {
    assert_eq!(
        Redacted::path(Path::new("/films/Mr.Bean")).to_string(),
        "path#88436281"
    );
}

#[test]
fn a_path_without_an_extension_is_only_a_hash() {
    let shown = Redacted::path(Path::new("/films/Glass Harbour")).to_string();
    assert_eq!(shown.len(), "path#".len() + 8, "{shown}");
}

#[test]
fn a_file_of_a_source_shows_the_hash_of_its_path_there() {
    let file = VPath::new(SourceId(7), "Films/Glass Harbour.mkv").unwrap();
    assert_eq!(Redacted::file(&file).to_string(), "file#19ecec57.mkv");
}

#[test]
fn titles_and_other_text_never_show_an_extension() {
    assert_eq!(
        Redacted::title("Glass Harbour").to_string(),
        "title#400713d5"
    );
    assert_eq!(
        Redacted::text("server", "Glass Harbour (2021).mkv").to_string(),
        "server#7bf2a7b3"
    );
}

#[test]
fn the_hash_is_the_start_of_sha_256() {
    assert_eq!(short_hash("https://example.org/a"), "b5b10dd0");
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_unicode_is_hashed_too() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/films/\xff.mkv"));
    let shown = Redacted::path(path).to_string();
    assert!(
        shown.starts_with("path#") && shown.ends_with(".mkv"),
        "{shown}"
    );
}
