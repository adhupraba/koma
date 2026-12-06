//! The app identity from `crates/koma-app/Cargo.toml`, the one config file for it (ADR-0023, ADR-0034).

use crate::system::System;
use anyhow::{Context, anyhow};
use std::collections::BTreeMap;
use std::io::Write;

/// The manifest that holds the identity, relative to the workspace root.
pub const MANIFEST: &str = "crates/koma-app/Cargo.toml";

/// Who the app is, as packaging shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppIdentity {
    /// Reverse-DNS app ID.
    pub identifier: String,
    /// The name people see.
    pub product_name: String,
    /// The publisher installers show.
    pub publisher: String,
}

/// Reads the identity from `[package.metadata.packager]` in [`MANIFEST`].
///
/// # Errors
/// Fails when the manifest cannot be read or parsed, or a key is missing or not a string.
pub fn read(sys: &dyn System) -> anyhow::Result<AppIdentity> {
    let text = sys
        .read_to_string(MANIFEST)
        .with_context(|| format!("cannot read {MANIFEST}"))?;
    let table: toml::Table = text
        .parse()
        .with_context(|| format!("{MANIFEST} is not valid TOML"))?;
    Ok(AppIdentity {
        identifier: packager_string(&table, "identifier")?,
        product_name: packager_string(&table, "productName")?,
        publisher: packager_string(&table, "publisher")?,
    })
}

/// The string at `package.metadata.packager.<key>`.
fn packager_string(table: &toml::Table, key: &str) -> anyhow::Result<String> {
    ["package", "metadata", "packager"]
        .iter()
        .try_fold(table, |current, part| {
            current.get(*part).and_then(toml::Value::as_table)
        })
        .and_then(|packager| packager.get(key))
        .and_then(toml::Value::as_str)
        .map(ToString::to_string)
        .ok_or_else(|| {
            anyhow!("`package.metadata.packager.{key}` is missing or not a string in {MANIFEST}")
        })
}

/// Compares every copy of the identity outside the packager section with `id`.
///
/// `files` maps a path (the Flatpak files, derived from the identifier, and [`MANIFEST`]) to its text. Returns one
/// message per mismatch or missing copy, in a stable order.
#[must_use]
pub fn problems(id: &AppIdentity, files: &BTreeMap<String, String>) -> Vec<String> {
    let base = format!("packaging/flatpak/{}", id.identifier);
    let mut found = Vec::new();
    let yml = format!("{base}.yml");
    if let Some(text) = copy(&mut found, files, &yml) {
        let got = text
            .lines()
            .find_map(|line| line.strip_prefix("id:"))
            .map(|value| value.trim().trim_matches(['\'', '"']).to_owned());
        differs(&mut found, &yml, "id", got, &id.identifier);
    }
    let desktop = format!("{base}.desktop");
    if let Some(text) = copy(&mut found, files, &desktop) {
        let entry = |key: &str| {
            text.lines()
                .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
                .map(|value| value.trim().to_owned())
        };
        differs(
            &mut found,
            &desktop,
            "Name",
            entry("Name"),
            &id.product_name,
        );
        differs(&mut found, &desktop, "Icon", entry("Icon"), &id.identifier);
    }
    let metainfo = format!("{base}.metainfo.xml");
    if let Some(text) = copy(&mut found, files, &metainfo) {
        let (developer, rest) = split_developer(text);
        differs(
            &mut found,
            &metainfo,
            "id",
            element(&rest, "id"),
            &id.identifier,
        );
        differs(
            &mut found,
            &metainfo,
            "name",
            element(&rest, "name"),
            &id.product_name,
        );
        differs(
            &mut found,
            &metainfo,
            "developer name",
            element(&developer, "name"),
            &id.publisher,
        );
    }
    if let Some(text) = copy(&mut found, files, MANIFEST) {
        manifest_problems(&mut found, id, text);
    }
    found
}

/// Prints every mismatch between the identity and its copies; true when there is none.
///
/// # Errors
/// Fails when the identity cannot be read from [`MANIFEST`].
pub fn check(sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let id = read(sys)?;
    let base = format!("packaging/flatpak/{}", id.identifier);
    let files: BTreeMap<String, String> = [
        format!("{base}.yml"),
        format!("{base}.desktop"),
        format!("{base}.metainfo.xml"),
        MANIFEST.to_owned(),
    ]
    .into_iter()
    .filter_map(|path| Some((path.clone(), sys.read_to_string(&path).ok()?)))
    .collect();
    let found = problems(&id, &files);
    for problem in &found {
        let _ = writeln!(out, "{problem}");
    }
    Ok(found.is_empty())
}

/// The text of `path`, or a "missing" problem.
fn copy<'a>(
    found: &mut Vec<String>,
    files: &'a BTreeMap<String, String>,
    path: &str,
) -> Option<&'a str> {
    let text = files.get(path).map(String::as_str);
    if text.is_none() {
        found.push(format!("{path}: missing"));
    }
    text
}

fn differs(found: &mut Vec<String>, path: &str, what: &str, got: Option<String>, want: &str) {
    if got.as_deref() != Some(want) {
        let got = got.unwrap_or_else(|| "(missing)".to_owned());
        found.push(format!("{path}: {what} {got} differs from {want}"));
    }
}

fn manifest_problems(found: &mut Vec<String>, id: &AppIdentity, text: &str) {
    let Ok(table) = text.parse::<toml::Table>() else {
        found.push(format!("{MANIFEST}: is not valid TOML"));
        return;
    };
    let want = vec![id.publisher.clone()];
    let authors = table
        .get("package")
        .and_then(|package| package.get("authors"))
        .and_then(toml::Value::as_array)
        .map(|list| {
            list.iter()
                .map(|author| author.as_str().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        });
    if authors.as_ref() != Some(&want) {
        let got = authors.map_or_else(|| "(missing)".to_owned(), |list| format!("{list:?}"));
        found.push(format!("{MANIFEST}: authors {got} differ from {want:?}"));
    }
    for (key, want) in [
        ("CompanyName", &id.publisher),
        ("ProductName", &id.product_name),
    ] {
        let got = ["package", "metadata", "winresource", key]
            .iter()
            .try_fold(toml::Value::Table(table.clone()), |value, part| {
                value.get(*part).cloned()
            })
            .and_then(|value| value.as_str().map(str::to_owned));
        differs(found, MANIFEST, &format!("winresource {key}"), got, want);
    }
}

/// The `<developer>` element's text and the text without it, so `<name>` is not ambiguous.
fn split_developer(text: &str) -> (String, String) {
    let Some(start) = text.find("<developer") else {
        return (String::new(), text.to_owned());
    };
    let end = text[start..]
        .find("</developer>")
        .map_or(text.len(), |offset| start + offset + "</developer>".len());
    (
        text[start..end].to_owned(),
        format!("{}{}", &text[..start], &text[end..]),
    )
}

/// The text of the first `<tag>…</tag>`.
fn element(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = text.find(&open)? + open.len();
    let length = text[start..].find(&format!("</{tag}>"))?;
    Some(text[start..start + length].trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const FLATPAK: &str = "packaging/flatpak/io.github.adhupraba.koma.yml";
    const DESKTOP: &str = "packaging/flatpak/io.github.adhupraba.koma.desktop";
    const METAINFO: &str = "packaging/flatpak/io.github.adhupraba.koma.metainfo.xml";
    const YML_TEXT: &str = "id: io.github.adhupraba.koma\ncommand: koma\n";
    const DESKTOP_TEXT: &str =
        "[Desktop Entry]\nName=Koma\nExec=koma\nIcon=io.github.adhupraba.koma\n";
    const METAINFO_TEXT: &str = "<component>\n  <id>io.github.adhupraba.koma</id>\n  <name>Koma</name>\n  <developer id=\"x\">\n    <name>Koma contributors</name>\n  </developer>\n</component>\n";
    const MANIFEST_TEXT: &str = "[package]\nauthors = [\"Koma contributors\"]\n[package.metadata.packager]\nproductName = \"Koma\"\nidentifier = \"io.github.adhupraba.koma\"\npublisher = \"Koma contributors\"\n[package.metadata.winresource]\nCompanyName = \"Koma contributors\"\nProductName = \"Koma\"\n";

    fn identity() -> AppIdentity {
        AppIdentity {
            identifier: "io.github.adhupraba.koma".into(),
            product_name: "Koma".into(),
            publisher: "Koma contributors".into(),
        }
    }

    fn copies() -> BTreeMap<String, String> {
        [
            (FLATPAK, YML_TEXT),
            (DESKTOP, DESKTOP_TEXT),
            (METAINFO, METAINFO_TEXT),
            (MANIFEST, MANIFEST_TEXT),
        ]
        .into_iter()
        .map(|(path, text)| (path.to_owned(), text.to_owned()))
        .collect()
    }

    fn with(path: &str, from: &str, to: &str) -> BTreeMap<String, String> {
        let mut files = copies();
        let text = files[path].replace(from, to);
        assert_ne!(text, files[path], "test edit must change the file");
        files.insert(path.to_owned(), text);
        files
    }

    #[test]
    fn matching_copies_pass() {
        assert_eq!(problems(&identity(), &copies()), Vec::<String>::new());
    }

    #[test]
    fn flatpak_id_mismatch_is_reported() {
        let files = with(
            FLATPAK,
            "id: io.github.adhupraba.koma",
            "id: io.example.other",
        );
        assert_eq!(
            problems(&identity(), &files),
            [
                "packaging/flatpak/io.github.adhupraba.koma.yml: id io.example.other differs from io.github.adhupraba.koma"
            ]
        );
    }

    #[test]
    fn desktop_name_mismatch_is_reported() {
        let files = with(DESKTOP, "Name=Koma", "Name=Other");
        assert_eq!(
            problems(&identity(), &files),
            [format!("{DESKTOP}: Name Other differs from Koma")]
        );
    }

    #[test]
    fn desktop_icon_mismatch_is_reported() {
        let files = with(DESKTOP, "Icon=io.github.adhupraba.koma", "Icon=other");
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{DESKTOP}: Icon other differs from io.github.adhupraba.koma"
            )]
        );
    }

    #[test]
    fn metainfo_id_mismatch_is_reported() {
        let files = with(
            METAINFO,
            "<id>io.github.adhupraba.koma</id>",
            "<id>other</id>",
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{METAINFO}: id other differs from io.github.adhupraba.koma"
            )]
        );
    }

    #[test]
    fn metainfo_name_mismatch_is_reported() {
        let files = with(METAINFO, "<name>Koma</name>", "<name>Other</name>");
        assert_eq!(
            problems(&identity(), &files),
            [format!("{METAINFO}: name Other differs from Koma")]
        );
    }

    #[test]
    fn metainfo_developer_mismatch_is_reported() {
        let files = with(
            METAINFO,
            "<name>Koma contributors</name>",
            "<name>Someone</name>",
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{METAINFO}: developer name Someone differs from Koma contributors"
            )]
        );
    }

    #[test]
    fn metainfo_without_developer_reports_missing_developer() {
        let mut files = copies();
        files.insert(
            METAINFO.to_owned(),
            "<id>io.github.adhupraba.koma</id><name>Koma</name>".to_owned(),
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{METAINFO}: developer name (missing) differs from Koma contributors"
            )]
        );
    }

    #[test]
    fn winresource_company_mismatch_is_reported() {
        let files = with(
            MANIFEST,
            "CompanyName = \"Koma contributors\"",
            "CompanyName = \"X\"",
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{MANIFEST}: winresource CompanyName X differs from Koma contributors"
            )]
        );
    }

    #[test]
    fn winresource_product_mismatch_is_reported() {
        let files = with(MANIFEST, "ProductName = \"Koma\"", "ProductName = \"X\"");
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{MANIFEST}: winresource ProductName X differs from Koma"
            )]
        );
    }

    #[test]
    fn authors_mismatch_is_reported() {
        let files = with(
            MANIFEST,
            "authors = [\"Koma contributors\"]",
            "authors = [\"A\", \"B\"]",
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{MANIFEST}: authors [\"A\", \"B\"] differ from [\"Koma contributors\"]"
            )]
        );
    }

    #[test]
    fn missing_authors_and_winresource_are_reported() {
        let mut files = copies();
        files.insert(MANIFEST.to_owned(), "[package]\n".to_owned());
        assert_eq!(
            problems(&identity(), &files),
            [
                format!("{MANIFEST}: authors (missing) differ from [\"Koma contributors\"]"),
                format!(
                    "{MANIFEST}: winresource CompanyName (missing) differs from Koma contributors"
                ),
                format!("{MANIFEST}: winresource ProductName (missing) differs from Koma"),
            ]
        );
    }

    #[test]
    fn invalid_manifest_is_reported() {
        let mut files = copies();
        files.insert(MANIFEST.to_owned(), "[package".to_owned());
        assert_eq!(
            problems(&identity(), &files),
            [format!("{MANIFEST}: is not valid TOML")]
        );
    }

    #[test]
    fn missing_copy_is_reported() {
        for path in [FLATPAK, DESKTOP, METAINFO, MANIFEST] {
            let mut files = copies();
            files.remove(path);
            assert_eq!(problems(&identity(), &files), [format!("{path}: missing")]);
        }
    }

    #[test]
    fn unclosed_elements_count_as_missing() {
        let mut files = copies();
        files.insert(
            METAINFO.to_owned(),
            "<id>io.github.adhupraba.koma</id><name>Koma</name><developer><name>Koma contributors"
                .to_owned(),
        );
        assert_eq!(
            problems(&identity(), &files),
            [format!(
                "{METAINFO}: developer name (missing) differs from Koma contributors"
            )]
        );
        files.insert(
            METAINFO.to_owned(),
            "<id>io.github.adhupraba.koma".to_owned(),
        );
        assert_eq!(problems(&identity(), &files).len(), 3);
    }

    #[test]
    fn missing_keys_are_reported_as_missing() {
        let mut files = copies();
        files.insert(FLATPAK.to_owned(), "command: koma\n".to_owned());
        files.insert(DESKTOP.to_owned(), "[Desktop Entry]\n".to_owned());
        files.insert(METAINFO.to_owned(), "<component/>".to_owned());
        assert_eq!(
            problems(&identity(), &files),
            [
                format!("{FLATPAK}: id (missing) differs from io.github.adhupraba.koma"),
                format!("{DESKTOP}: Name (missing) differs from Koma"),
                format!("{DESKTOP}: Icon (missing) differs from io.github.adhupraba.koma"),
                format!("{METAINFO}: id (missing) differs from io.github.adhupraba.koma"),
                format!("{METAINFO}: name (missing) differs from Koma"),
                format!("{METAINFO}: developer name (missing) differs from Koma contributors"),
            ]
        );
    }

    fn system() -> FakeSystem {
        let mut sys = FakeSystem::default();
        for (path, text) in copies() {
            sys = sys.with_file(&path, &text);
        }
        sys
    }

    #[test]
    fn check_is_silent_when_copies_match() {
        let mut out = Vec::new();
        assert!(check(&mut system(), &mut out).unwrap());
        assert_eq!(String::from_utf8(out).unwrap(), "");
    }

    #[test]
    fn check_prints_each_problem() {
        let mut sys = system().with_file(DESKTOP, "[Desktop Entry]\nName=Koma\nIcon=x\n");
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("{DESKTOP}: Icon x differs from io.github.adhupraba.koma\n")
        );
    }

    #[test]
    fn check_reports_unreadable_copy_as_missing() {
        let mut sys = FakeSystem::default().with_file(MANIFEST, MANIFEST_TEXT);
        let mut out = Vec::new();
        assert!(!check(&mut sys, &mut out).unwrap());
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains(&format!("{FLATPAK}: missing\n"))
        );
    }
}
