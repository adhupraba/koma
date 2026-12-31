//! The pin file `xtask/ffmpeg.toml`: sources, hashes and options of the FFmpeg and libass stack build.
//!
//! [Verify] V-100: the GPG fingerprints of the pinned tarballs belong on the projects' own pages (the keys were
//! checked from keyservers only, and `HarfBuzz` and `FriBidi` publish no signature).

use crate::tools::{HostArch, HostOs, sha256_hex};
use anyhow::anyhow;

/// The pin file, relative to the workspace root.
pub const PINS_PATH: &str = "xtask/ffmpeg.toml";

/// A pinned source archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    /// Where to download it (https, `.tar.xz` or `.tar.gz`).
    pub url: String,
    /// The expected SHA-256, 64 lowercase hex digits.
    pub sha256: String,
    /// Optional unpacked top-level directory name when it differs from the archive stem.
    pub folder: Option<String>,
}

impl Archive {
    /// The last URL segment: the name the download is saved under.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.url
            .rsplit_once('/')
            .map_or(self.url.as_str(), |(_, name)| name)
    }

    /// The folder the archive unpacks to: `folder` when specified, else the file name without `.tar.xz` or `.tar.gz`.
    #[must_use]
    pub fn folder(&self) -> &str {
        if let Some(folder) = &self.folder {
            return folder.as_str();
        }
        let name = self.file_name();
        name.strip_suffix(".tar.xz")
            .or_else(|| name.strip_suffix(".tar.gz"))
            .unwrap_or(name)
    }

    /// The `tar` extract flag matching this archive's compression (`-xzf` for `.tar.gz`, `-xJf` for `.tar.xz`).
    #[must_use]
    pub fn tar_extract_flag(&self) -> &'static str {
        if self.url.ends_with(".tar.gz") {
            "-xzf"
        } else {
            "-xJf"
        }
    }
}

/// One carried libass patch, an upstream commit or Koma's own, and the expected SHA-256 of its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    /// The upstream commit id (`commit`), or the name of a patch of Koma's own (`local`).
    pub name: String,
    /// The expected SHA-256 of the patch file, 64 lowercase hex digits.
    pub sha256: String,
}

impl Patch {
    /// The patch file, relative to the workspace root.
    #[must_use]
    pub fn path(&self) -> String {
        format!("xtask/patches/libass/{}.patch", self.name)
    }
}

/// Everything `xtask/ffmpeg.toml` defines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pins {
    /// Raised when a change in the build code changes the output.
    pub revision: u32,
    /// FFmpeg itself.
    pub ffmpeg: Archive,
    /// The AV1 decoder.
    pub dav1d: Archive,
    /// zlib (built on Windows only).
    pub zlib: Archive,
    /// Khronos Vulkan API headers (installed on Linux only for Vulkan Video 1.4).
    pub vulkan_headers: Archive,
    /// Configure options for every OS.
    pub configure: Vec<String>,
    /// Extra configure options on Linux.
    pub configure_linux: Vec<String>,
    /// Extra configure options on macOS.
    pub configure_macos: Vec<String>,
    /// Extra configure options on Windows.
    pub configure_windows: Vec<String>,
    /// Extra configure options on Windows arm64.
    pub configure_windows_arm64: Vec<String>,
    /// Meson options for dav1d.
    pub dav1d_options: Vec<String>,
    /// `FreeType` (built on Windows and macOS only).
    pub freetype: Archive,
    /// `HarfBuzz` (built on Windows and macOS only).
    pub harfbuzz: Archive,
    /// `FriBidi` (built on Windows and macOS only).
    pub fribidi: Archive,
    /// libass (built on every OS).
    pub libass: Archive,
    /// Meson options for `FreeType`.
    pub freetype_options: Vec<String>,
    /// Meson options for `HarfBuzz`.
    pub harfbuzz_options: Vec<String>,
    /// Meson options for `FriBidi`.
    pub fribidi_options: Vec<String>,
    /// Meson options for libass on Windows.
    pub libass_options: Vec<String>,
    /// Autotools options for libass on Linux.
    pub libass_configure_linux: Vec<String>,
    /// Autotools options for libass on macOS.
    pub libass_configure_macos: Vec<String>,
    /// The carried patches for libass, in application order.
    pub libass_patches: Vec<Patch>,
}

impl Pins {
    /// The configure options for `os` and `arch`: the common ones, then the OS's own, then the Windows arm64 ones.
    #[must_use]
    pub fn configure_for(&self, os: HostOs, arch: HostArch) -> Vec<String> {
        let own = match os {
            HostOs::Linux => &self.configure_linux,
            HostOs::MacOs => &self.configure_macos,
            HostOs::Windows => &self.configure_windows,
        };
        let mut options: Vec<String> = self.configure.iter().chain(own).cloned().collect();
        if os == HostOs::Windows && arch == HostArch::Arm64 {
            options.extend(self.configure_windows_arm64.iter().cloned());
        }
        options
    }
}

/// The stamp of a pin file: the SHA-256 of its text, as lowercase hex.
#[must_use]
pub fn stamp(pins_text: &str) -> String {
    sha256_hex(pins_text.as_bytes())
}

/// Parses the text of the pin file.
///
/// # Errors
/// Fails when the text is not TOML, a key is missing or of the wrong type (the error names the dotted key), a
/// hash is not 64 lowercase hex digits, a patch commit is not 40 lowercase hex digits or a local patch name is not `koma-` and then lowercase letters,
/// digits or hyphens, an optional `folder` is
/// empty or not a string, or a URL is not `https://` ending in `.tar.xz` or `.tar.gz`.
pub fn parse_pins(text: &str) -> anyhow::Result<Pins> {
    let table: toml::Table = text
        .parse()
        .map_err(|error| anyhow!("{PINS_PATH} is not valid TOML: {error}"))?;
    let revision = table
        .get("revision")
        .and_then(toml::Value::as_integer)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| anyhow!("`revision` is missing or not a small number in {PINS_PATH}"))?;
    Ok(Pins {
        revision,
        ffmpeg: archive(&table, "ffmpeg")?,
        dav1d: archive(&table, "dav1d")?,
        zlib: archive(&table, "zlib")?,
        vulkan_headers: archive(&table, "vulkan_headers")?,
        configure: strings(&table, "configure", "common")?,
        configure_linux: strings(&table, "configure", "linux")?,
        configure_macos: strings(&table, "configure", "macos")?,
        configure_windows: strings(&table, "configure", "windows")?,
        configure_windows_arm64: strings(&table, "configure", "windows_arm64")?,
        dav1d_options: strings(&table, "dav1d", "options")?,
        freetype: archive(&table, "freetype")?,
        harfbuzz: archive(&table, "harfbuzz")?,
        fribidi: archive(&table, "fribidi")?,
        libass: archive(&table, "libass")?,
        freetype_options: strings(&table, "freetype", "options")?,
        harfbuzz_options: strings(&table, "harfbuzz", "options")?,
        fribidi_options: strings(&table, "fribidi", "options")?,
        libass_options: strings(&table, "libass", "options")?,
        libass_configure_linux: strings(&table, "libass", "configure_linux")?,
        libass_configure_macos: strings(&table, "libass", "configure_macos")?,
        libass_patches: patches(&table, "libass")?,
    })
}

/// The value at `section.key`.
fn value<'a>(table: &'a toml::Table, section: &str, key: &str) -> anyhow::Result<&'a toml::Value> {
    table
        .get(section)
        .and_then(toml::Value::as_table)
        .and_then(|inner| inner.get(key))
        .ok_or_else(|| anyhow!("`{section}.{key}` is missing in {PINS_PATH}"))
}

/// The string at `section.key`.
fn string(table: &toml::Table, section: &str, key: &str) -> anyhow::Result<String> {
    value(table, section, key)?
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| anyhow!("`{section}.{key}` is not a string in {PINS_PATH}"))
}

/// The array of strings at `section.key`.
fn strings(table: &toml::Table, section: &str, key: &str) -> anyhow::Result<Vec<String>> {
    value(table, section, key)?
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .map(|item| item.as_str().map(ToOwned::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| anyhow!("`{section}.{key}` is not an array of strings in {PINS_PATH}"))
}

/// The patch list at `[section].patches`, with each name and hash checked.
fn patches(table: &toml::Table, section: &str) -> anyhow::Result<Vec<Patch>> {
    let items = value(table, section, "patches")?
        .as_array()
        .ok_or_else(|| anyhow!("`{section}.patches` is not an array in {PINS_PATH}"))?;
    let mut result = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let entry = item
            .as_table()
            .ok_or_else(|| anyhow!("`{section}.patches[{index}]` is not a table in {PINS_PATH}"))?;
        let name = patch_name(entry, section, index)?;
        let sha256 = entry
            .get("sha256")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| {
                anyhow!(
                    "`{section}.patches[{index}].sha256` is missing or not a string in {PINS_PATH}"
                )
            })?;
        if !is_lower_hex(sha256, 64) {
            return Err(anyhow!(
                "`{section}.patches[{index}].sha256` must be 64 lowercase hex digits in {PINS_PATH}"
            ));
        }
        result.push(Patch {
            name,
            sha256: sha256.to_owned(),
        });
    }
    Ok(result)
}

/// The name of one patch entry: `local`, a patch of Koma's own, or else the upstream `commit`. A local name is
/// part of a file path, so only lowercase letters, digits and hyphens may follow its `koma-`.
fn patch_name(entry: &toml::Table, section: &str, index: usize) -> anyhow::Result<String> {
    let key = |name: &str| format!("`{section}.patches[{index}].{name}`");
    if let Some(local) = entry.get("local") {
        if entry.contains_key("commit") {
            return Err(anyhow!(
                "{} cannot go with a `commit` in {PINS_PATH}",
                key("local")
            ));
        }
        return local
            .as_str()
            .filter(|name| is_local_name(name))
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                anyhow!(
                    "{} must be `koma-` and then lowercase letters, digits or hyphens in {PINS_PATH}",
                    key("local")
                )
            });
    }
    let commit = entry
        .get("commit")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| {
            anyhow!(
                "{} is missing or not a string in {PINS_PATH}",
                key("commit")
            )
        })?;
    if !is_lower_hex(commit, 40) {
        return Err(anyhow!(
            "{} must be 40 lowercase hex digits in {PINS_PATH}",
            key("commit")
        ));
    }
    Ok(commit.to_owned())
}

/// Whether `name` may name a patch of Koma's own.
fn is_local_name(name: &str) -> bool {
    name.strip_prefix("koma-").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    })
}

/// Whether `text` is exactly `length` lowercase ASCII hex digits.
fn is_lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// The archive in `[section]`, with its URL, hash and optional folder checked.
fn archive(table: &toml::Table, section: &str) -> anyhow::Result<Archive> {
    let url = string(table, section, "url")?;
    let sha256 = string(table, section, "sha256")?;
    if !url.starts_with("https://") || !(url.ends_with(".tar.xz") || url.ends_with(".tar.gz")) {
        return Err(anyhow!(
            "`{section}.url` must start with https:// and end with .tar.xz or .tar.gz in {PINS_PATH}"
        ));
    }
    if !is_lower_hex(&sha256, 64) {
        return Err(anyhow!(
            "`{section}.sha256` must be 64 lowercase hex digits in {PINS_PATH}"
        ));
    }
    let folder = match table
        .get(section)
        .and_then(toml::Value::as_table)
        .and_then(|inner| inner.get("folder"))
    {
        None => None,
        Some(value) => {
            let name = value
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or_else(|| {
                    anyhow!("`{section}.folder` must be a non-empty string in {PINS_PATH}")
                })?;
            Some(name.to_owned())
        }
    };
    Ok(Archive {
        url,
        sha256,
        folder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const REAL: &str = include_str!("../../ffmpeg.toml");

    /// The pin file's own `revision = N` line, so a bump edits only `xtask/ffmpeg.toml`.
    fn revision_line() -> String {
        format!("revision = {}", parse_pins(REAL).unwrap().revision)
    }

    #[test]
    fn the_real_pin_file_parses() {
        let pins = parse_pins(REAL).unwrap();
        assert_eq!(pins.ffmpeg.folder(), "ffmpeg-9.1");
        assert_eq!(pins.ffmpeg.tar_extract_flag(), "-xJf");
        assert_eq!(pins.dav1d.file_name(), "dav1d-1.5.5.tar.xz");
        assert_eq!(pins.zlib.folder(), "zlib-1.4");
        assert_eq!(
            pins.vulkan_headers.file_name(),
            "vulkan-sdk-1.4.341.0.tar.gz"
        );
        assert_eq!(
            pins.vulkan_headers.folder(),
            "Vulkan-Headers-vulkan-sdk-1.4.341.0"
        );
        assert_eq!(pins.vulkan_headers.tar_extract_flag(), "-xzf");
        assert_eq!(pins.freetype.file_name(), "freetype-2.15.0.tar.xz");
        assert_eq!(pins.freetype.folder(), "freetype-2.15.0");
        assert_eq!(pins.harfbuzz.file_name(), "harfbuzz-15.2.0.tar.xz");
        assert_eq!(pins.harfbuzz.folder(), "harfbuzz-15.2.0");
        assert_eq!(pins.fribidi.file_name(), "fribidi-1.0.18.tar.xz");
        assert_eq!(pins.fribidi.folder(), "fribidi-1.0.18");
        assert_eq!(pins.libass.file_name(), "libass-0.17.5.tar.xz");
        assert_eq!(pins.libass.folder(), "libass-0.17.5");
        assert!(pins.revision >= 4);
        assert!(REAL.contains(&revision_line()));
        assert!(pins.configure.contains(&"--disable-autodetect".to_owned()));
        assert!(
            pins.dav1d_options
                .contains(&"-Denable_tools=false".to_owned())
        );
        for option in [
            "--enable-fontconfig",
            "--enable-coretext",
            "-Ddirectwrite=enabled",
            "-Dharfbuzz=disabled",
            "-Ddocs=false",
            "-Dasm=enabled",
            "-Dauto_features=disabled",
            "-Dgpu_demo=disabled",
        ] {
            let found = [
                &pins.freetype_options,
                &pins.harfbuzz_options,
                &pins.fribidi_options,
                &pins.libass_options,
                &pins.libass_configure_linux,
                &pins.libass_configure_macos,
            ]
            .iter()
            .any(|options| options.contains(&option.to_owned()));
            assert!(found, "{option}");
        }
        assert_eq!(
            pins.libass_patches
                .iter()
                .map(|patch| patch.name.as_str())
                .collect::<Vec<_>>(),
            [
                "89cc0f4e450d64f74281a17d7f11ed05229665e8",
                "be773a5a24dcc678fe6c5c89abb8f0468da5cf22",
                "587bec52029c73d8f9a5fd8ce1663939d7991639",
                "koma-memory-bounds",
                "koma-clang-arm64-asm",
            ]
        );
        assert_eq!(
            pins.libass_patches[3].path(),
            "xtask/patches/libass/koma-memory-bounds.patch"
        );
        assert_eq!(
            pins.libass_patches[4].path(),
            "xtask/patches/libass/koma-clang-arm64-asm.patch"
        );
        for forbidden in ["--enable-gpl", "--enable-nonfree", "--enable-version3"] {
            assert!(!REAL.contains(forbidden));
        }
    }

    fn replace_in_table(text: &str, section: &str, from: &str, to: &str) -> String {
        let header = format!("[{section}]");
        let start = text.find(&header).unwrap();
        let body_start = start + header.len();
        let end = text[body_start..]
            .find("\n[")
            .map_or(text.len(), |offset| body_start + offset);
        let mut result = String::new();
        result.push_str(&text[..start]);
        result.push_str(&text[start..end].replacen(from, to, 1));
        result.push_str(&text[end..]);
        result
    }

    #[test]
    fn every_new_key_is_required() {
        for (section, from, to, named) in [
            ("freetype", "[freetype]", "[freetypex]", "freetype.url"),
            (
                "freetype",
                "options = [",
                "optionsx = [",
                "freetype.options",
            ),
            ("harfbuzz", "[harfbuzz]", "[harfbuzzx]", "harfbuzz.url"),
            (
                "harfbuzz",
                "options = [",
                "optionsx = [",
                "harfbuzz.options",
            ),
            ("fribidi", "[fribidi]", "[fribidix]", "fribidi.url"),
            ("fribidi", "options = [", "optionsx = [", "fribidi.options"),
            ("libass", "[libass]", "[libassx]", "libass.url"),
            ("libass", "options = [", "optionsx = [", "libass.options"),
            (
                "libass",
                "configure_linux = [",
                "configure_linuxx = [",
                "libass.configure_linux",
            ),
            (
                "libass",
                "configure_macos = [",
                "configure_macosx = [",
                "libass.configure_macos",
            ),
            ("libass", "patches = [", "patchesx = [", "libass.patches"),
        ] {
            let text = replace_in_table(REAL, section, from, to);
            let error = parse_pins(&text).unwrap_err().to_string();
            assert!(error.contains(named), "{named}: {error}");
        }
    }

    fn uppercase_hex(hash: &str) -> String {
        let upper = hash.to_uppercase();
        assert_ne!(upper, hash);
        upper
    }

    #[test]
    fn patch_commits_and_hashes_are_validated_by_index() {
        let pins = parse_pins(REAL).unwrap();
        let first = &pins.libass_patches[0];
        let second = &pins.libass_patches[1];
        let invalid_commit = REAL.replacen(&first.name, &first.name.to_uppercase(), 1);
        let error = parse_pins(&invalid_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].commit"), "{error}");
        let short_commit = REAL.replacen(&first.name, &first.name[..39], 1);
        let error = parse_pins(&short_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].commit"), "{error}");
        let non_hex_commit = REAL.replacen(&first.name, &format!("{}g", &first.name[..39]), 1);
        let error = parse_pins(&non_hex_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].commit"), "{error}");

        let invalid_hash = REAL.replacen(&first.sha256, &uppercase_hex(&first.sha256), 1);
        let error = parse_pins(&invalid_hash).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].sha256"), "{error}");
        let short_hash = REAL.replacen(&first.sha256, &first.sha256[..63], 1);
        let error = parse_pins(&short_hash).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].sha256"), "{error}");
        let non_hex_hash = REAL.replacen(&first.sha256, &format!("{}g", &first.sha256[..63]), 1);
        let error = parse_pins(&non_hex_hash).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].sha256"), "{error}");

        let bad_second_commit = REAL.replacen(&second.name, &second.name.to_uppercase(), 1);
        let error = parse_pins(&bad_second_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[1].commit"), "{error}");
        let second_entry = format!(
            "{{ commit = \"{}\", sha256 = \"{}\" }}",
            second.name, second.sha256
        );
        let bad_second_hash = REAL.replacen(
            &second_entry,
            &format!(
                "{{ commit = \"{}\", sha256 = \"{}\" }}",
                second.name,
                uppercase_hex(&second.sha256)
            ),
            1,
        );
        let error = parse_pins(&bad_second_hash).unwrap_err().to_string();
        assert!(error.contains("libass.patches[1].sha256"), "{error}");
    }

    #[test]
    fn malformed_patch_entries_are_named() {
        let pins = parse_pins(REAL).unwrap();
        let first = &pins.libass_patches[0];
        let not_array = REAL.replacen("patches = [", "patches = 5\nunused = [", 1);
        let error = parse_pins(&not_array).unwrap_err().to_string();
        assert!(error.contains("libass.patches"), "{error}");

        let entry = format!(
            "{{ commit = \"{}\", sha256 = \"{}\" }}",
            first.name, first.sha256
        );
        let not_table = REAL.replacen(&entry, "\"x\"", 1);
        let error = parse_pins(&not_table).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0]"), "{error}");

        let missing_commit = REAL.replacen(
            &format!("commit = \"{}\"", first.name),
            "commitx = \"x\"",
            1,
        );
        let error = parse_pins(&missing_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].commit"), "{error}");

        let wrong_commit = REAL.replacen(&format!("commit = \"{}\"", first.name), "commit = 7", 1);
        let error = parse_pins(&wrong_commit).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].commit"), "{error}");

        let missing_hash_key = REAL.replacen(
            &entry,
            &format!(
                "{{ commit = \"{}\", shax = \"{}\" }}",
                first.name, first.sha256
            ),
            1,
        );
        let error = parse_pins(&missing_hash_key).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].sha256"), "{error}");
        let wrong_hash = REAL.replacen(
            &entry,
            &format!("{{ commit = \"{}\", sha256 = 7 }}", first.name),
            1,
        );
        let error = parse_pins(&wrong_hash).unwrap_err().to_string();
        assert!(error.contains("libass.patches[0].sha256"), "{error}");
    }

    #[test]
    fn a_local_patch_name_is_validated() {
        let entry = "local = \"koma-memory-bounds\"";
        for bad in [
            "local = \"\"",
            "local = \"memory-bounds\"",
            "local = \"koma-\"",
            "local = \"koma-Bounds\"",
            "local = \"koma-a/../b\"",
            "local = \"koma-a.b\"",
            "local = 7",
            "local = \"koma-a\", commit = \"89cc0f4e450d64f74281a17d7f11ed05229665e8\"",
        ] {
            let text = REAL.replacen(entry, bad, 1);
            let error = parse_pins(&text).unwrap_err().to_string();
            assert!(error.contains("libass.patches[3].local"), "{bad}: {error}");
        }
        let text = REAL.replacen(entry, "local = \"koma-fix-2\"", 1);
        assert_eq!(
            parse_pins(&text).unwrap().libass_patches[3].name,
            "koma-fix-2"
        );
    }

    #[test]
    fn the_flatpak_manifest_applies_every_libass_patch_in_order() {
        let pins = parse_pins(REAL).unwrap();
        let manifest = include_str!("../../../packaging/flatpak/io.github.adhupraba.koma.yml");
        let applied: Vec<&str> = manifest
            .lines()
            .filter_map(|line| line.trim().strip_prefix("path: ../../"))
            .filter(|path| path.starts_with("xtask/patches/libass/"))
            .collect();
        let pinned: Vec<String> = pins.libass_patches.iter().map(Patch::path).collect();
        assert_eq!(applied, pinned);
    }

    #[test]
    fn libass_patch_files_match_their_pins() {
        let pins = parse_pins(REAL).unwrap();
        for patch in &pins.libass_patches {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("patches/libass")
                .join(format!("{}.patch", patch.name));
            let bytes = std::fs::read(&path).unwrap();
            let shown = path.display().to_string();
            assert_eq!(sha256_hex(&bytes), patch.sha256, "{shown}");
        }
    }

    #[test]
    fn configure_for_puts_common_options_first() {
        let pins = parse_pins(REAL).unwrap();
        let linux = pins.configure_for(HostOs::Linux, HostArch::X64);
        assert_eq!(&linux[..pins.configure.len()], pins.configure.as_slice());
        assert!(linux.contains(&"--enable-pthreads".to_owned()));
        assert!(linux.contains(&"--enable-vulkan".to_owned()));
        assert!(linux.contains(&"--enable-vaapi".to_owned()));
        assert!(linux.contains(&"--enable-libdrm".to_owned()));
        assert!(linux.contains(&r"--extra-ldsoflags=-Wl,-rpath,\\\$\$\$\$ORIGIN".to_owned()));
        assert!(!linux.contains(&"--toolchain=msvc".to_owned()));
        assert_eq!(linux, pins.configure_for(HostOs::Linux, HostArch::Arm64));
        let windows = pins.configure_for(HostOs::Windows, HostArch::X64);
        assert!(windows.contains(&"--toolchain=msvc".to_owned()));
        assert!(!windows.contains(&"--arch=aarch64".to_owned()));
        assert!(!windows.contains(&"--as=clang".to_owned()));
        assert!(!windows.contains(&"--enable-pthreads".to_owned()));
        assert!(!windows.contains(&"--enable-vulkan".to_owned()));
        let windows_arm64 = pins.configure_for(HostOs::Windows, HostArch::Arm64);
        assert_eq!(&windows_arm64[..windows.len()], windows.as_slice());
        assert_eq!(
            &windows_arm64[windows.len()..],
            ["--arch=aarch64", "--as=clang"]
        );
        let macos = pins.configure_for(HostOs::MacOs, HostArch::Arm64);
        assert!(macos.contains(&"--install-name-dir=@rpath".to_owned()));
        assert!(!macos.contains(&"--toolchain=msvc".to_owned()));
        assert!(!macos.contains(&"--enable-vaapi".to_owned()));
        assert!(!macos.contains(&"--arch=aarch64".to_owned()));
    }

    #[test]
    fn a_missing_key_is_named() {
        let text = REAL.replace("[dav1d]", "[dav1dx]");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("dav1d.url")
        );
    }

    #[test]
    fn a_wrong_type_is_named() {
        let text = REAL.replacen(
            "url = \"https://ffmpeg.org",
            "url = 5\nold = \"https://ffmpeg.org",
            1,
        );
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.url")
        );
        let text = REAL.replace("common = [", "common = 5\nold = [");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("configure.common")
        );
        let text = REAL.replace("\"--toolchain=msvc\"", "5");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("configure.windows")
        );
        let text = REAL.replace("windows_arm64 = [", "windows_arm64 = 5\nold = [");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("configure.windows_arm64")
        );
        let text = REAL.replace(&revision_line(), "revision = \"1\"");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("revision")
        );
        let text = REAL.replace(&revision_line(), "revision = -1");
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("revision")
        );
    }

    #[test]
    fn every_key_is_required() {
        for (from, to, named) in [
            ("[zlib]", "[zlibx]", "zlib.url"),
            (
                "[vulkan_headers]",
                "[vulkan_headersx]",
                "vulkan_headers.url",
            ),
            ("[ffmpeg]", "[ffmpegx]", "ffmpeg.url"),
            ("sha256 = \"1a4d", "shax = \"1a4d", "ffmpeg.sha256"),
            ("linux = [", "linuxx = [", "configure.linux"),
            ("macos = [", "macosx = [", "configure.macos"),
            ("windows = [", "windowsx = [", "configure.windows"),
            (
                "windows_arm64 = [",
                "windows_arm64x = [",
                "configure.windows_arm64",
            ),
            ("common = [", "commonx = [", "configure.common"),
            ("options = [", "optionsx = [", "dav1d.options"),
        ] {
            let text = REAL.replacen(from, to, 1);
            let error = parse_pins(&text).unwrap_err().to_string();
            assert!(error.contains(named), "{named}: {error}");
        }
    }

    #[test]
    fn invalid_toml_is_reported() {
        assert!(
            parse_pins("[")
                .unwrap_err()
                .to_string()
                .contains("not valid TOML")
        );
    }

    #[test]
    fn hashes_must_be_64_lowercase_hex() {
        let text = REAL.replacen("1a4d394a", "1A4D394A", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.sha256")
        );
        let text = REAL.replacen("1a4d394a", "1a4d394", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.sha256")
        );
        let text = REAL.replacen("1a4d394a", "1a4d394g", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.sha256")
        );
        let text = REAL.replacen("1a4d394a", "0a4d394f", 1);
        assert!(parse_pins(&text).is_ok());
    }

    #[test]
    fn urls_must_be_https_tar_xz_or_tar_gz() {
        let text = REAL.replacen("https://ffmpeg.org", "http://ffmpeg.org", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.url")
        );
        let text = REAL.replacen("ffmpeg-9.1.tar.xz", "ffmpeg-9.1.zip", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.url")
        );
        let text = REAL.replacen("ffmpeg-9.1.tar.xz", "ffmpeg-9.1.tar.gz", 1);
        let parsed = parse_pins(&text).unwrap();
        assert_eq!(parsed.ffmpeg.folder(), "ffmpeg-9.1");
        assert_eq!(parsed.ffmpeg.tar_extract_flag(), "-xzf");
    }

    #[test]
    fn optional_folder_must_be_a_non_empty_string() {
        let text = REAL.replacen(
            "folder = \"Vulkan-Headers-vulkan-sdk-1.4.341.0\"",
            "folder = \"\"",
            1,
        );
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("vulkan_headers.folder")
        );
        let text = REAL.replacen(
            "folder = \"Vulkan-Headers-vulkan-sdk-1.4.341.0\"",
            "folder = 7",
            1,
        );
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("vulkan_headers.folder")
        );
    }

    #[test]
    fn a_url_without_a_slash_is_its_own_file_name() {
        let archive = Archive {
            url: "x".to_owned(),
            sha256: String::new(),
            folder: None,
        };
        assert_eq!(archive.file_name(), "x");
        assert_eq!(archive.folder(), "x");
        assert_eq!(archive.tar_extract_flag(), "-xJf");
    }

    #[test]
    fn the_stamp_is_the_hash_of_the_text() {
        assert_eq!(
            stamp(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_ne!(
            stamp(REAL),
            stamp(&REAL.replace(
                &revision_line(),
                &format!("revision = {}", parse_pins(REAL).unwrap().revision + 1)
            ))
        );
    }
}
