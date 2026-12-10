//! The pin file `xtask/ffmpeg.toml`: sources, hashes and configure options of the FFmpeg build.

use crate::tools::{HostOs, sha256_hex};
use anyhow::anyhow;

/// The pin file, relative to the workspace root.
pub const PINS_PATH: &str = "xtask/ffmpeg.toml";

/// A pinned source archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archive {
    /// Where to download it (https, `.tar.xz`).
    pub url: String,
    /// The expected SHA-256, 64 lowercase hex digits.
    pub sha256: String,
}

impl Archive {
    /// The last URL segment: the name the download is saved under.
    #[must_use]
    pub fn file_name(&self) -> &str {
        self.url
            .rsplit_once('/')
            .map_or(self.url.as_str(), |(_, name)| name)
    }

    /// The file name without `.tar.xz`: the folder the archive unpacks to.
    #[must_use]
    pub fn folder(&self) -> &str {
        let name = self.file_name();
        name.strip_suffix(".tar.xz").unwrap_or(name)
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
    /// Configure options for every OS.
    pub configure: Vec<String>,
    /// Extra configure options on Linux.
    pub configure_linux: Vec<String>,
    /// Extra configure options on macOS.
    pub configure_macos: Vec<String>,
    /// Extra configure options on Windows.
    pub configure_windows: Vec<String>,
    /// Meson options for dav1d.
    pub dav1d_options: Vec<String>,
}

impl Pins {
    /// The configure options for `os`: the common ones, then the OS's own.
    #[must_use]
    pub fn configure_for(&self, os: HostOs) -> Vec<String> {
        let own = match os {
            HostOs::Linux => &self.configure_linux,
            HostOs::MacOs => &self.configure_macos,
            HostOs::Windows => &self.configure_windows,
        };
        self.configure.iter().chain(own).cloned().collect()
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
/// hash is not 64 lowercase hex digits, or a URL is not `https://` ending in `.tar.xz`.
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
        configure: strings(&table, "configure", "common")?,
        configure_linux: strings(&table, "configure", "linux")?,
        configure_macos: strings(&table, "configure", "macos")?,
        configure_windows: strings(&table, "configure", "windows")?,
        dav1d_options: strings(&table, "dav1d", "options")?,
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

/// The archive in `[section]`, with its URL and hash checked.
fn archive(table: &toml::Table, section: &str) -> anyhow::Result<Archive> {
    let url = string(table, section, "url")?;
    let sha256 = string(table, section, "sha256")?;
    if !url.starts_with("https://") || !url.ends_with(".tar.xz") {
        return Err(anyhow!(
            "`{section}.url` must start with https:// and end with .tar.xz in {PINS_PATH}"
        ));
    }
    let lowercase_hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    if sha256.len() != 64 || !sha256.chars().all(lowercase_hex) {
        return Err(anyhow!(
            "`{section}.sha256` must be 64 lowercase hex digits in {PINS_PATH}"
        ));
    }
    Ok(Archive { url, sha256 })
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = include_str!("../../ffmpeg.toml");

    /// The pin file's own `revision = N` line, so a bump edits only `xtask/ffmpeg.toml`.
    fn revision_line() -> String {
        format!("revision = {}", parse_pins(REAL).unwrap().revision)
    }

    #[test]
    fn the_real_pin_file_parses() {
        let pins = parse_pins(REAL).unwrap();
        assert_eq!(pins.ffmpeg.folder(), "ffmpeg-9.1");
        assert_eq!(pins.dav1d.file_name(), "dav1d-1.5.5.tar.xz");
        assert_eq!(pins.zlib.folder(), "zlib-1.4");
        assert!(pins.revision >= 1);
        assert!(REAL.contains(&revision_line()));
        assert!(pins.configure.contains(&"--disable-autodetect".to_owned()));
        assert!(
            pins.dav1d_options
                .contains(&"-Denable_tools=false".to_owned())
        );
        for forbidden in ["--enable-gpl", "--enable-nonfree", "--enable-version3"] {
            assert!(!REAL.contains(forbidden));
        }
    }

    #[test]
    fn configure_for_puts_common_options_first() {
        let pins = parse_pins(REAL).unwrap();
        let linux = pins.configure_for(HostOs::Linux);
        assert_eq!(&linux[..pins.configure.len()], pins.configure.as_slice());
        assert!(linux.contains(&"--enable-pthreads".to_owned()));
        assert!(linux.contains(&r"--extra-ldsoflags=-Wl,-rpath,\\\$\$\$\$ORIGIN".to_owned()));
        assert!(!linux.contains(&"--toolchain=msvc".to_owned()));
        let windows = pins.configure_for(HostOs::Windows);
        assert!(windows.contains(&"--toolchain=msvc".to_owned()));
        assert!(!windows.contains(&"--enable-pthreads".to_owned()));
        let macos = pins.configure_for(HostOs::MacOs);
        assert!(macos.contains(&"--install-name-dir=@rpath".to_owned()));
        assert!(!macos.contains(&"--toolchain=msvc".to_owned()));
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
            ("[ffmpeg]", "[ffmpegx]", "ffmpeg.url"),
            ("sha256 = \"1a4d", "shax = \"1a4d", "ffmpeg.sha256"),
            ("linux = [", "linuxx = [", "configure.linux"),
            ("macos = [", "macosx = [", "configure.macos"),
            ("windows = [", "windowsx = [", "configure.windows"),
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
    fn urls_must_be_https_tar_xz() {
        let text = REAL.replacen("https://ffmpeg.org", "http://ffmpeg.org", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.url")
        );
        let text = REAL.replacen("ffmpeg-9.1.tar.xz", "ffmpeg-9.1.tar.gz", 1);
        assert!(
            parse_pins(&text)
                .unwrap_err()
                .to_string()
                .contains("ffmpeg.url")
        );
    }

    #[test]
    fn a_url_without_a_slash_is_its_own_file_name() {
        let archive = Archive {
            url: "x".to_owned(),
            sha256: String::new(),
        };
        assert_eq!(archive.file_name(), "x");
        assert_eq!(archive.folder(), "x");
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
