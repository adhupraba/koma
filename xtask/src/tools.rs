//! Build tools `cargo-packager` downloads, pinned by SHA-256 and placed in its tool cache first (ADR-0034).
//!
//! `cargo-packager` 0.11.8 downloads some tools without a checksum and one from the moving `continuous` tag
//! (`package/appimage/mod.rs:26-40`, `package/nsis/mod.rs:317`) and skips any tool already in its cache. Placing
//! checked copies there first makes every packaging run use exactly these files.

use crate::system::{System, remove_dir_if_present, run_checked};
use anyhow::{Context, bail};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write;

/// The operating system `cargo xtask package` runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostOs {
    /// Linux: `AppImage` and `.deb`.
    Linux,
    /// macOS: `.app` and DMG.
    MacOs,
    /// Windows: NSIS installer.
    Windows,
}

impl HostOs {
    /// The OS for a `std::env::consts::OS` name.
    ///
    /// # Errors
    /// Fails for an OS Koma does not package for.
    pub fn from_name(name: &str) -> anyhow::Result<Self> {
        match name {
            "linux" => Ok(Self::Linux),
            "macos" => Ok(Self::MacOs),
            "windows" => Ok(Self::Windows),
            other => bail!("Koma is not packaged on {other}"),
        }
    }

    /// The OS this program runs on.
    ///
    /// # Errors
    /// Fails for an OS Koma does not package for.
    pub fn current() -> anyhow::Result<Self> {
        Self::from_name(std::env::consts::OS)
    }
}

/// How a downloaded tool is placed in the cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unpack {
    /// Copied as is to `dest`.
    File,
    /// A zip archive extracted into the folder `dest`, dropping `strip_components` leading folders, optionally only
    /// `member`.
    Zip {
        /// Leading path components dropped from every entry.
        strip_components: u32,
        /// The one entry to extract, or `None` for all.
        member: Option<&'static str>,
    },
}

/// One tool download with its expected hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedTool {
    /// Where it goes, relative to the tool cache, with `/` separators.
    pub dest: &'static str,
    /// Where it comes from.
    pub url: &'static str,
    /// Its SHA-256, lowercase hex.
    pub sha256: &'static str,
    /// How it is placed.
    pub unpack: Unpack,
}

// URLs as in cargo-packager 0.11.8, except the AppImage plugin, which comes from a dated release instead of
// `continuous`. Hashes computed from downloads on 2026-12-06; the NSIS zip and nsis_tauri_utils.dll also match the
// SHA-1 that cargo-packager pins for them.

/// The `AppImage` type 2 runtime inside the tool cache, for `LDAI_RUNTIME_FILE`.
pub const APPIMAGE_RUNTIME: &str = "AppImage/runtime-x86_64";

const LINUX_TOOLS: &[PinnedTool] = &[
    PinnedTool {
        dest: "AppImage/AppRun-x86_64",
        url: "https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64",
        sha256: "f30140a43a0a59e46db21bdefdf749b9e9f2c6946e92afabbacf98b8ae73fb4f",
        unpack: Unpack::File,
    },
    PinnedTool {
        dest: "AppImage/linuxdeploy-x86_64.AppImage",
        url: "https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy/linuxdeploy-x86_64.AppImage",
        sha256: "e762bea85c8eb0d4b3508d46e5c1f037f717d0f9303ae3b4aafc8b04991fa1ef",
        unpack: Unpack::File,
    },
    PinnedTool {
        dest: "AppImage/linuxdeploy-plugin-appimage.AppImage",
        url: "https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/1-alpha-20250213-1/linuxdeploy-plugin-appimage-x86_64.AppImage",
        sha256: "992d502a248e14ab185448ddf6f6e7d25558cb84d4623c354c3af350c25fccb3",
        unpack: Unpack::File,
    },
    // Not a cargo-packager download: appimagetool (inside the plugin) fetches this runtime from the moving
    // `continuous` tag unless `--runtime-file` names one; `cargo xtask package` passes it as `LDAI_RUNTIME_FILE`.
    PinnedTool {
        dest: APPIMAGE_RUNTIME,
        url: "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
        sha256: "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d",
        unpack: Unpack::File,
    },
];

const WINDOWS_TOOLS: &[PinnedTool] = &[
    PinnedTool {
        dest: "NSIS",
        url: "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.9/nsis-3.09.zip",
        sha256: "f5dc52eef1f3884230520199bac6f36b82d643d86b003ce51bd24b05c6ba7c91",
        unpack: Unpack::Zip {
            strip_components: 1,
            member: None,
        },
    },
    PinnedTool {
        dest: "NSIS/Plugins/x86-unicode",
        url: "https://github.com/tauri-apps/binary-releases/releases/download/nsis-plugins-v0/NSIS-ApplicationID.zip",
        sha256: "1c2772b0edfb0f96a7524734d6c8fac1fc011f26221faf88f3ed2c950f0c06c0",
        unpack: Unpack::Zip {
            strip_components: 1,
            member: Some("ReleaseUnicode/ApplicationID.dll"),
        },
    },
    PinnedTool {
        dest: "NSIS/Plugins/x86-unicode/nsis_tauri_utils.dll",
        url: "https://github.com/tauri-apps/nsis-tauri-utils/releases/download/nsis_tauri_utils-v0.2.1/nsis_tauri_utils.dll",
        sha256: "0eed48313a7f904d7cc1977b70000ab3f11f18cadc8e6a69b807d288ca71f9db",
        unpack: Unpack::File,
    },
];

/// The tools `cargo-packager` needs on `os`, in install order; none on macOS.
#[must_use]
pub fn pinned_tools(os: HostOs) -> &'static [PinnedTool] {
    match os {
        HostOs::Linux => LINUX_TOOLS,
        HostOs::MacOs => &[],
        HostOs::Windows => WINDOWS_TOOLS,
    }
}

/// The SHA-256 of `bytes`, lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// `cargo-packager`'s tool cache: `dirs::cache_dir()` joined with `.cargo-packager` (`package/context.rs:23-25`).
///
/// # Errors
/// Fails when the variable the location comes from is unset.
pub fn tool_cache_dir(os: HostOs, sys: &dyn System) -> anyhow::Result<String> {
    let home = || sys.env_var("HOME").context("HOME is not set");
    let cache = match os {
        HostOs::Linux => match sys.env_var("XDG_CACHE_HOME") {
            Some(xdg) if xdg.starts_with('/') => xdg,
            _ => format!("{}/.cache", home()?),
        },
        HostOs::MacOs => format!("{}/Library/Caches", home()?),
        HostOs::Windows => sys
            .env_var("LOCALAPPDATA")
            .context("LOCALAPPDATA is not set")?,
    };
    Ok(format!("{cache}/.cargo-packager"))
}

/// Places the pinned tools for `os` in the tool cache.
///
/// # Errors
/// See [`install`].
pub fn seed(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<()> {
    install(os, pinned_tools(os), sys, out)
}

/// Replaces the tools' folders in the tool cache with fresh, checked downloads of `tools`.
///
/// # Errors
/// Fails when a download fails or its SHA-256 differs from the pinned one, or a file operation fails.
pub fn install(
    os: HostOs,
    tools: &[PinnedTool],
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    if tools.is_empty() {
        return Ok(());
    }
    let cache = tool_cache_dir(os, sys)?;
    // Whole folders go: a zip can bring files a later row extracts into (the NSIS zip's own plugins).
    let folders: BTreeSet<&str> = tools
        .iter()
        .filter_map(|tool| tool.dest.split('/').next())
        .collect();
    for folder in folders {
        remove_dir_if_present(sys, &format!("{cache}/{folder}"))?;
    }
    let downloads = format!("{cache}/downloads");
    sys.create_dir_all(&downloads)?;
    for tool in tools {
        let name = tool.url.rsplit('/').next().unwrap_or(tool.url);
        let download = format!("{downloads}/{name}");
        run_checked(
            sys,
            "curl",
            &["-fsSL", "--retry", "3", "-o", &download, tool.url],
        )?;
        let actual =
            sha256_hex(&sys.read_bytes(&download).with_context(|| {
                format!("cannot read {download}, downloaded from {}", tool.url)
            })?);
        if actual != tool.sha256 {
            bail!(
                "{}: SHA-256 {actual} differs from the pinned {}",
                tool.url,
                tool.sha256
            );
        }
        let dest = format!("{cache}/{}", tool.dest);
        match tool.unpack {
            Unpack::File => {
                sys.copy(&download, &dest)?;
                if os == HostOs::Linux {
                    run_checked(sys, "chmod", &["764", &dest])?;
                }
            }
            Unpack::Zip {
                strip_components,
                member,
            } => {
                sys.create_dir_all(&dest)?;
                let strip = format!("--strip-components={strip_components}");
                let mut args = vec![
                    "-xf",
                    download.as_str(),
                    "-C",
                    dest.as_str(),
                    strip.as_str(),
                ];
                args.extend(member);
                run_checked(sys, "tar", &args)?;
            }
        }
        let _ = writeln!(out, "[ok] pinned tool {}", tool.dest);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    /// SHA-256 of "abc" (FIPS 180-2 example).
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    const LINUX_TOOLS: &[PinnedTool] = &[
        PinnedTool {
            dest: "AppImage/AppRun-x86_64",
            url: "https://example.test/AppRun-x86_64",
            sha256: ABC,
            unpack: Unpack::File,
        },
        PinnedTool {
            dest: "AppImage/linuxdeploy-x86_64.AppImage",
            url: "https://example.test/linuxdeploy-x86_64.AppImage",
            sha256: ABC,
            unpack: Unpack::File,
        },
    ];

    const WINDOWS_TOOLS: &[PinnedTool] = &[
        PinnedTool {
            dest: "NSIS",
            url: "https://example.test/nsis.zip",
            sha256: ABC,
            unpack: Unpack::Zip {
                strip_components: 1,
                member: None,
            },
        },
        PinnedTool {
            dest: "NSIS/Plugins/x86-unicode",
            url: "https://example.test/app-id.zip",
            sha256: ABC,
            unpack: Unpack::Zip {
                strip_components: 1,
                member: Some("ReleaseUnicode/ApplicationID.dll"),
            },
        },
        PinnedTool {
            dest: "NSIS/Plugins/x86-unicode/utils.dll",
            url: "https://example.test/utils.dll",
            sha256: ABC,
            unpack: Unpack::File,
        },
    ];

    const LINUX_CACHE: &str = "/home/u/.cache/.cargo-packager";
    const WINDOWS_CACHE: &str = r"C:\Users\u\AppData\Local/.cargo-packager";

    fn linux() -> FakeSystem {
        FakeSystem::default()
            .with_env("HOME", "/home/u")
            .with_file(&format!("{LINUX_CACHE}/downloads/AppRun-x86_64"), "abc")
            .with_file(
                &format!("{LINUX_CACHE}/downloads/linuxdeploy-x86_64.AppImage"),
                "abc",
            )
    }

    fn install_into(os: HostOs, tools: &[PinnedTool], sys: &mut FakeSystem) -> anyhow::Result<()> {
        install(os, tools, sys, &mut Vec::new())
    }

    #[test]
    fn sha256_of_abc() {
        assert_eq!(sha256_hex(b"abc"), ABC);
    }

    #[test]
    fn host_os_from_name() {
        assert_eq!(HostOs::from_name("linux").unwrap(), HostOs::Linux);
        assert_eq!(HostOs::from_name("macos").unwrap(), HostOs::MacOs);
        assert_eq!(HostOs::from_name("windows").unwrap(), HostOs::Windows);
    }

    #[test]
    fn unknown_host_os_fails() {
        let error = HostOs::from_name("freebsd").unwrap_err().to_string();
        assert!(error.contains("freebsd"), "{error}");
    }

    #[test]
    fn current_host_os_is_supported() {
        assert!(HostOs::current().is_ok());
    }

    #[test]
    fn cache_dir_linux_prefers_xdg() {
        let sys = FakeSystem::default()
            .with_env("HOME", "/home/u")
            .with_env("XDG_CACHE_HOME", "/x/cache");
        assert_eq!(
            tool_cache_dir(HostOs::Linux, &sys).unwrap(),
            "/x/cache/.cargo-packager"
        );
    }

    #[test]
    fn cache_dir_linux_ignores_relative_xdg() {
        let sys = FakeSystem::default()
            .with_env("HOME", "/home/u")
            .with_env("XDG_CACHE_HOME", "cache");
        assert_eq!(tool_cache_dir(HostOs::Linux, &sys).unwrap(), LINUX_CACHE);
    }

    #[test]
    fn cache_dir_linux_falls_back_to_home() {
        let sys = FakeSystem::default().with_env("HOME", "/home/u");
        assert_eq!(tool_cache_dir(HostOs::Linux, &sys).unwrap(), LINUX_CACHE);
    }

    #[test]
    fn cache_dir_macos() {
        let sys = FakeSystem::default().with_env("HOME", "/Users/u");
        assert_eq!(
            tool_cache_dir(HostOs::MacOs, &sys).unwrap(),
            "/Users/u/Library/Caches/.cargo-packager"
        );
    }

    #[test]
    fn cache_dir_windows_keeps_backslashes() {
        let sys = FakeSystem::default().with_env("LOCALAPPDATA", r"C:\Users\u\AppData\Local");
        assert_eq!(
            tool_cache_dir(HostOs::Windows, &sys).unwrap(),
            WINDOWS_CACHE
        );
    }

    #[test]
    fn cache_dir_without_home_fails() {
        let error = tool_cache_dir(HostOs::Linux, &FakeSystem::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("HOME"), "{error}");
        let error = tool_cache_dir(HostOs::MacOs, &FakeSystem::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("HOME"), "{error}");
    }

    #[test]
    fn cache_dir_without_localappdata_fails() {
        let error = tool_cache_dir(HostOs::Windows, &FakeSystem::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("LOCALAPPDATA"), "{error}");
    }

    #[test]
    fn linux_seeds_files_with_exec_bit() {
        let mut sys = linux();
        install_into(HostOs::Linux, LINUX_TOOLS, &mut sys).unwrap();
        let c = LINUX_CACHE;
        assert_eq!(
            sys.commands,
            [
                format!("[remove] {c}/AppImage"),
                format!("[mkdir] {c}/downloads"),
                format!(
                    "curl -fsSL --retry 3 -o {c}/downloads/AppRun-x86_64 https://example.test/AppRun-x86_64"
                ),
                format!("[copy] {c}/downloads/AppRun-x86_64 {c}/AppImage/AppRun-x86_64"),
                format!("chmod 764 {c}/AppImage/AppRun-x86_64"),
                format!(
                    "curl -fsSL --retry 3 -o {c}/downloads/linuxdeploy-x86_64.AppImage https://example.test/linuxdeploy-x86_64.AppImage"
                ),
                format!(
                    "[copy] {c}/downloads/linuxdeploy-x86_64.AppImage {c}/AppImage/linuxdeploy-x86_64.AppImage"
                ),
                format!("chmod 764 {c}/AppImage/linuxdeploy-x86_64.AppImage"),
            ]
        );
    }

    #[test]
    fn windows_extracts_nsis_and_plugins() {
        let c = WINDOWS_CACHE;
        let mut sys = FakeSystem::default()
            .with_env("LOCALAPPDATA", r"C:\Users\u\AppData\Local")
            .with_file(&format!("{c}/downloads/nsis.zip"), "abc")
            .with_file(&format!("{c}/downloads/app-id.zip"), "abc")
            .with_file(&format!("{c}/downloads/utils.dll"), "abc");
        install_into(HostOs::Windows, WINDOWS_TOOLS, &mut sys).unwrap();
        assert_eq!(
            sys.commands,
            [
                format!("[remove] {c}/NSIS"),
                format!("[mkdir] {c}/downloads"),
                format!(
                    "curl -fsSL --retry 3 -o {c}/downloads/nsis.zip https://example.test/nsis.zip"
                ),
                format!("[mkdir] {c}/NSIS"),
                format!("tar -xf {c}/downloads/nsis.zip -C {c}/NSIS --strip-components=1"),
                format!(
                    "curl -fsSL --retry 3 -o {c}/downloads/app-id.zip https://example.test/app-id.zip"
                ),
                format!("[mkdir] {c}/NSIS/Plugins/x86-unicode"),
                format!(
                    "tar -xf {c}/downloads/app-id.zip -C {c}/NSIS/Plugins/x86-unicode --strip-components=1 ReleaseUnicode/ApplicationID.dll"
                ),
                format!(
                    "curl -fsSL --retry 3 -o {c}/downloads/utils.dll https://example.test/utils.dll"
                ),
                format!("[copy] {c}/downloads/utils.dll {c}/NSIS/Plugins/x86-unicode/utils.dll"),
            ]
        );
    }

    #[test]
    fn macos_seeds_nothing() {
        let mut sys = FakeSystem::default();
        seed(HostOs::MacOs, &mut sys, &mut Vec::new()).unwrap();
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn mismatched_download_fails() {
        let mut sys = linux().with_file(&format!("{LINUX_CACHE}/downloads/AppRun-x86_64"), "abd");
        let error = install_into(HostOs::Linux, LINUX_TOOLS, &mut sys)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("https://example.test/AppRun-x86_64"),
            "{error}"
        );
        assert!(error.contains(ABC), "{error}");
        assert!(error.contains(&sha256_hex(b"abd")), "{error}");
        assert!(!sys.commands.iter().any(|c| c.starts_with("[copy]")));
    }

    #[test]
    fn seed_checks_the_pinned_hashes() {
        let mut sys = linux();
        let error = seed(HostOs::Linux, &mut sys, &mut Vec::new())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(pinned_tools(HostOs::Linux)[0].url),
            "{error}"
        );
    }

    #[test]
    fn existing_tool_is_replaced() {
        let mut sys = linux();
        install_into(HostOs::Linux, LINUX_TOOLS, &mut sys).unwrap();
        assert_eq!(sys.commands[0], format!("[remove] {LINUX_CACHE}/AppImage"));
    }

    #[test]
    fn failed_download_stops_seeding() {
        let c = LINUX_CACHE;
        let curl = format!(
            "curl -fsSL --retry 3 -o {c}/downloads/AppRun-x86_64 https://example.test/AppRun-x86_64"
        );
        let mut sys = linux().with_run(&curl, false, 0);
        let error = install_into(HostOs::Linux, LINUX_TOOLS, &mut sys)
            .unwrap_err()
            .to_string();
        assert!(error.contains("curl"), "{error}");
        assert_eq!(sys.commands.last(), Some(&curl));
    }

    #[test]
    fn every_failing_step_stops_linux_install() {
        let c = LINUX_CACHE;
        let cases = [
            FakeSystem::default(),
            linux().with_unwritable(&format!("{c}/AppImage")),
            linux().with_unwritable(&format!("{c}/downloads")),
            linux().with_unwritable(&format!("{c}/AppImage/AppRun-x86_64")),
            linux().with_run(&format!("chmod 764 {c}/AppImage/AppRun-x86_64"), false, 0),
        ];
        for mut sys in cases {
            assert!(install_into(HostOs::Linux, LINUX_TOOLS, &mut sys).is_err());
        }
    }

    #[test]
    fn every_failing_step_stops_windows_install() {
        let c = WINDOWS_CACHE;
        let windows = || {
            FakeSystem::default()
                .with_env("LOCALAPPDATA", r"C:\Users\u\AppData\Local")
                .with_file(&format!("{c}/downloads/nsis.zip"), "abc")
        };
        let cases = [
            windows()
                .with_file(&format!("{c}/downloads/app-id.zip"), "abc")
                .with_unwritable(&format!("{c}/NSIS/Plugins/x86-unicode")),
            windows().with_run(
                &format!("tar -xf {c}/downloads/nsis.zip -C {c}/NSIS --strip-components=1"),
                false,
                0,
            ),
        ];
        for mut sys in cases {
            assert!(install_into(HostOs::Windows, WINDOWS_TOOLS, &mut sys).is_err());
        }
    }

    #[test]
    fn unreadable_download_fails() {
        let mut sys = FakeSystem::default().with_env("HOME", "/home/u");
        assert!(install_into(HostOs::Linux, LINUX_TOOLS, &mut sys).is_err());
    }

    #[test]
    fn pinned_tables_are_well_formed() {
        for (os, folder) in [(HostOs::Linux, "AppImage/"), (HostOs::Windows, "NSIS")] {
            let tools = pinned_tools(os);
            assert!(!tools.is_empty());
            for tool in tools {
                assert!(tool.dest.starts_with(folder), "{}", tool.dest);
                assert!(tool.url.starts_with("https://github.com/"), "{}", tool.url);
                assert!(!tool.url.contains("/continuous/"), "{}", tool.url);
                assert_eq!(tool.sha256.len(), 64, "{}", tool.url);
                assert!(
                    tool.sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                );
            }
        }
        assert_eq!(pinned_tools(HostOs::Windows)[0].dest, "NSIS");
        assert!(pinned_tools(HostOs::MacOs).is_empty());
    }
}
