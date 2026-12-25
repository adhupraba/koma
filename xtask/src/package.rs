//! `cargo xtask package`: builds the installable packages for this OS with `cargo-packager`, bundles Koma's
//! pinned native runtime libraries, and checks them (ADR-0023, ADR-0034, ADR-0037, ADR-0038, ADR-0052).

use crate::ffmpeg;
use crate::identity::{self, AppIdentity};
use crate::system::{System, remove_dir_if_present, run_checked, stdout_of};
use crate::tools::{self, APPIMAGE_RUNTIME, HostOs, PinnedTool};
use anyhow::{Context, bail, ensure};
use std::collections::BTreeMap;
use std::io::Write;

/// Where the packages go, relative to the workspace root.
pub const OUT_DIR: &str = "target/packages";
/// Where the host OS's runtime libraries are staged for `cargo-packager`.
pub const STAGE_DIR: &str = "target/package-libs";
/// The checked-in entitlements: the hardened runtime with no exceptions (ADR-0023).
pub const ENTITLEMENTS: &str = "crates/koma-app/macos/entitlements.plist";
/// The program inside every package.
const BINARY: &str = "koma";
const BUILD: [&str; 5] = ["build", "--release", "--locked", "-p", "koma-app"];
const DEB_CHECK_DIR: &str = "target/packages/deb-check";
const DEB_DEPENDS: [&str; 8] = [
    "libasound2t64 | libasound2",
    "libfontconfig1",
    "libfreetype6",
    "libharfbuzz0b",
    "libfribidi0",
    "libva2",
    "libva-drm2",
    "libdrm2",
];
const LINUX_LIB_PREFIXES: [&str; 6] = [
    "libavutil.so.",
    "libavcodec.so.",
    "libavformat.so.",
    "libswresample.so.",
    "libdav1d.so.",
    "libass.so.",
];
const MACOS_LIB_PREFIXES: [&str; 9] = [
    "libavutil.",
    "libavcodec.",
    "libavformat.",
    "libswresample.",
    "libdav1d.",
    "libass.",
    "libfreetype.",
    "libharfbuzz.",
    "libfribidi.",
];
const WINDOWS_DLL_STEMS: [&str; 9] = [
    "avutil",
    "avcodec",
    "avformat",
    "swresample",
    "dav1d",
    "ass",
    "freetype",
    "harfbuzz",
    "fribidi",
];

/// Selects the runtime shared libraries to bundle for `os` from a directory listing of
/// `.ffmpeg/install/lib` (Linux and macOS) or `.ffmpeg/install/bin` (Windows).
///
/// Linux picks only SONAME files (`lib<name>.so.<major>`), macOS picks only versioned dylibs
/// (`lib<name>.<major>.dylib`), and Windows picks matching `*.dll` files.
///
/// # Errors
/// Fails when any required library is missing from `listing`, naming every missing entry.
pub fn runtime_libraries(os: HostOs, listing: &[String]) -> anyhow::Result<Vec<String>> {
    let mut selected = Vec::new();
    let mut missing = Vec::new();
    match os {
        HostOs::Linux => {
            for prefix in LINUX_LIB_PREFIXES {
                match listing.iter().find(|name| is_linux_soname(name, prefix)) {
                    Some(name) => selected.push(name.clone()),
                    None => missing.push(format!("{prefix}<major>")),
                }
            }
        }
        HostOs::MacOs => {
            for prefix in MACOS_LIB_PREFIXES {
                match listing.iter().find(|name| is_macos_dylib(name, prefix)) {
                    Some(name) => selected.push(name.clone()),
                    None => missing.push(format!("{prefix}<major>.dylib")),
                }
            }
        }
        HostOs::Windows => {
            for stem in WINDOWS_DLL_STEMS {
                match listing.iter().find(|name| is_windows_dll(name, stem)) {
                    Some(name) => selected.push(name.clone()),
                    None => missing.push(format!("{stem}*.dll")),
                }
            }
        }
    }
    ensure!(
        missing.is_empty(),
        "missing runtime libraries: {}",
        missing.join(", ")
    );
    Ok(selected)
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_linux_soname(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(is_digits)
}

fn is_macos_dylib(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .and_then(|rest| rest.strip_suffix(".dylib"))
        .is_some_and(is_digits)
}

fn is_windows_dll(name: &str, wanted: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(stem) = lower.strip_suffix(".dll") else {
        return false;
    };
    let stem = stem.strip_prefix("lib").unwrap_or(stem);
    stem == wanted
        || stem
            .strip_prefix(wanted)
            .is_some_and(|rest| rest.starts_with('-'))
}

/// Builds and checks the packages for `os` with the pinned tools; `version` is the workspace version.
///
/// # Errors
/// See [`run_with`].
pub fn run(
    os: HostOs,
    version: &str,
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    run_with(os, version, tools::pinned_tools(os), sys, out)
}

/// Builds and checks the packages for `os`, placing `tools` in `cargo-packager`'s cache first.
///
/// # Errors
/// Fails when FFmpeg is not ready, a step fails, a bundled library is missing, or a package does
/// not match the identity and `version`.
pub fn run_with(
    os: HostOs,
    version: &str,
    tools: &[PinnedTool],
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<()> {
    if let Err(reason) = ffmpeg::env::ready(sys) {
        bail!("FFmpeg is {reason}");
    }
    let identity = identity::read(sys)?;
    // cargo-packager canonicalises --out-dir only when it exists (cli/mod.rs:116-121).
    remove_dir_if_present(sys, OUT_DIR)
        .and_then(|()| sys.create_dir_all(OUT_DIR))
        .with_context(|| format!("cannot recreate {OUT_DIR}"))?;
    remove_dir_if_present(sys, STAGE_DIR)
        .and_then(|()| sys.create_dir_all(STAGE_DIR))
        .with_context(|| format!("cannot recreate {STAGE_DIR}"))?;
    let lib_dir = source_lib_dir(os);
    let listing = sys
        .list_dir(lib_dir)
        .with_context(|| format!("cannot list {lib_dir}"))?;
    let libs = runtime_libraries(os, &listing)?;
    if os != HostOs::MacOs {
        for lib in &libs {
            sys.copy(&format!("{lib_dir}/{lib}"), &format!("{STAGE_DIR}/{lib}"))
                .with_context(|| format!("cannot stage {lib}"))?;
        }
    }
    tools::install(os, tools, sys, out)?;
    // Set FFmpeg's runtime library path only after `tools::install`: on Windows, overriding `PATH`
    // switches `Command::new("tar")` from `System32\tar.exe` (bsdtar) to Git's GNU `tar`.
    for (key, value) in ffmpeg::env::environment(os, sys) {
        sys.set_child_env(&key, &value);
    }
    run_checked(sys, "cargo", &BUILD)?;
    let expected = format!("{} {version}", identity.product_name);
    match os {
        HostOs::Linux => linux(sys, &identity, version, &expected, &libs)?,
        HostOs::MacOs => macos(sys, &identity, version, &expected, &libs)?,
        HostOs::Windows => windows(sys, &identity, version, &libs)?,
    }
    let _ = writeln!(out, "[ok] packages in {OUT_DIR} checked");
    Ok(())
}

fn source_lib_dir(os: HostOs) -> &'static str {
    match os {
        HostOs::Linux | HostOs::MacOs => ".ffmpeg/install/lib",
        HostOs::Windows => ".ffmpeg/install/bin",
    }
}

/// `cargo packager` arguments for `formats`.
fn packager(formats: &str) -> [&str; 8] {
    [
        "packager",
        "--release",
        "-p",
        "koma-app",
        "--out-dir",
        OUT_DIR,
        "--formats",
        formats,
    ]
}

fn linux(
    sys: &mut dyn System,
    identity: &AppIdentity,
    version: &str,
    expected: &str,
    libs: &[String],
) -> anyhow::Result<()> {
    let cache = tools::tool_cache_dir(HostOs::Linux, sys)?;
    let runtime = format!("LDAI_RUNTIME_FILE={cache}/{APPIMAGE_RUNTIME}");
    let mut args = vec![
        "-u",
        "LD_LIBRARY_PATH",
        runtime.as_str(),
        "APPIMAGE_EXTRACT_AND_RUN=1",
        "cargo",
    ];
    args.extend(packager("deb,appimage"));
    run_checked(sys, "env", &args)?;
    let deb = only_file(sys, ".deb")?;
    let field =
        |sys: &mut dyn System, name: &str| stdout_of(sys, "dpkg-deb", &["--field", &deb, name]);
    expect_equal("the .deb Version", &field(sys, "Version")?, version)?;
    expect_equal(
        "the .deb Maintainer",
        &field(sys, "Maintainer")?,
        &identity.publisher,
    )?;
    check_deb_depends(&field(sys, "Depends")?)?;
    run_checked(sys, "dpkg-deb", &["-x", &deb, DEB_CHECK_DIR])?;
    for lib in libs {
        let bundled = format!("{DEB_CHECK_DIR}/usr/lib/koma/{lib}");
        ensure!(sys.exists(&bundled), "{bundled} is missing from {deb}");
    }
    let deb_bin = format!("{DEB_CHECK_DIR}/usr/bin/{BINARY}");
    expect_equal(
        &format!("{deb_bin} --version"),
        &stdout_of(
            sys,
            "env",
            &["-u", "LD_LIBRARY_PATH", &deb_bin, "--version"],
        )?,
        expected,
    )?;
    expect_runtime_report(
        &format!("{deb_bin} --check-runtime"),
        &stdout_of(
            sys,
            "env",
            &["-u", "LD_LIBRARY_PATH", &deb_bin, "--check-runtime"],
        )?,
    )?;
    clean_deb_check(sys)?;
    let appimage = only_file(sys, ".AppImage")?;
    let reported = stdout_of(
        sys,
        "env",
        &[
            "-u",
            "LD_LIBRARY_PATH",
            "APPIMAGE_EXTRACT_AND_RUN=1",
            &appimage,
            "--version",
        ],
    )?;
    expect_equal(&format!("{appimage} --version"), &reported, expected)?;
    let runtime_report = stdout_of(
        sys,
        "env",
        &[
            "-u",
            "LD_LIBRARY_PATH",
            "APPIMAGE_EXTRACT_AND_RUN=1",
            &appimage,
            "--check-runtime",
        ],
    )?;
    expect_runtime_report(&format!("{appimage} --check-runtime"), &runtime_report)
}

fn clean_deb_check(sys: &mut dyn System) -> anyhow::Result<()> {
    remove_dir_if_present(sys, DEB_CHECK_DIR)
        .with_context(|| format!("cannot remove {DEB_CHECK_DIR}"))
}

fn check_deb_depends(depends: &str) -> anyhow::Result<()> {
    let entries: Vec<&str> = depends.split(',').map(str::trim).collect();
    for required in DEB_DEPENDS {
        ensure!(
            entries.contains(&required),
            "the .deb Depends `{}` is missing `{required}`",
            depends.trim()
        );
    }
    Ok(())
}

fn macos(
    sys: &mut dyn System,
    identity: &AppIdentity,
    version: &str,
    expected: &str,
    libs: &[String],
) -> anyhow::Result<()> {
    run_checked(sys, "cargo", &packager("app"))?;
    let app = format!("{OUT_DIR}/{}.app", identity.product_name);
    let frameworks = format!("{app}/Contents/Frameworks");
    sys.create_dir_all(&frameworks)
        .with_context(|| format!("cannot create {frameworks}"))?;
    let signer = sys
        .env_var("KOMA_MACOS_SIGNING_IDENTITY")
        .filter(|name| !name.is_empty());
    let (sign_as, timestamp) = match &signer {
        Some(name) => (name.as_str(), "--timestamp"),
        None => ("-", "--timestamp=none"),
    };
    for lib in libs {
        let dest = format!("{frameworks}/{lib}");
        sys.copy(&format!(".ffmpeg/install/lib/{lib}"), &dest)
            .with_context(|| format!("cannot copy {lib} into {frameworks}"))?;
        // Sign each dylib before the app bundle (inside-out), without app entitlements.
        run_checked(
            sys,
            "codesign",
            &[
                "--force",
                "--options",
                "runtime",
                timestamp,
                "--sign",
                sign_as,
                &dest,
            ],
        )?;
    }
    run_checked(
        sys,
        "codesign",
        &[
            "--force",
            "--options",
            "runtime",
            "--entitlements",
            ENTITLEMENTS,
            timestamp,
            "--sign",
            sign_as,
            &app,
        ],
    )?;
    run_checked(
        sys,
        "codesign",
        &["--verify", "--deep", "--strict", "--verbose=2", &app],
    )?;
    let details = sys
        .capture("codesign", &["-dv".to_owned(), app.clone()])
        .context("cannot start codesign")?;
    let hardened = format!("{}{}", details.stdout, details.stderr)
        .lines()
        .find(|line| line.contains("flags="))
        .is_some_and(|line| line.contains("runtime"));
    ensure!(hardened, "{app} is not signed with the hardened runtime");
    let program = format!("{app}/Contents/MacOS/{BINARY}");
    expect_equal(
        &format!("{program} --version"),
        &stdout_of(
            sys,
            "env",
            &["-u", "DYLD_LIBRARY_PATH", &program, "--version"],
        )?,
        expected,
    )?;
    expect_runtime_report(
        &format!("{program} --check-runtime"),
        &stdout_of(
            sys,
            "env",
            &["-u", "DYLD_LIBRARY_PATH", &program, "--check-runtime"],
        )?,
    )?;
    let dmg = format!("{OUT_DIR}/{}_{version}_aarch64.dmg", identity.product_name);
    run_checked(
        sys,
        "hdiutil",
        &[
            "create",
            "-volname",
            &identity.product_name,
            "-srcfolder",
            &app,
            "-ov",
            "-format",
            "UDZO",
            &dmg,
        ],
    )?;
    if let Some(name) = &signer {
        run_checked(
            sys,
            "codesign",
            &["--force", "--sign", name, "--timestamp", &dmg],
        )?;
    }
    Ok(())
}

fn windows(
    sys: &mut dyn System,
    identity: &AppIdentity,
    version: &str,
    libs: &[String],
) -> anyhow::Result<()> {
    run_checked(sys, "cargo", &packager("nsis"))?;
    let setup = only_file(sys, "-setup.exe")?;
    let install = format!(
        "$p = Start-Process -FilePath '{setup}' -ArgumentList '/S' -Wait -PassThru; exit $p.ExitCode"
    );
    run_checked(sys, "powershell", &["-NoProfile", "-Command", &install])?;
    let local = sys
        .env_var("LOCALAPPDATA")
        .context("LOCALAPPDATA is not set")?;
    let install_dir = format!("{local}\\{}", identity.product_name);
    let exe = format!("{install_dir}\\{BINARY}.exe");
    ensure!(
        sys.exists(&exe),
        "{exe} is missing after the silent install"
    );
    for lib in libs {
        let dll = format!("{install_dir}\\{lib}");
        ensure!(
            sys.exists(&dll),
            "{dll} is missing after the silent install"
        );
    }
    let info = stdout_of(
        sys,
        "powershell",
        &["-NoProfile", "-Command", &version_info_script(&exe)],
    )?;
    let fields: BTreeMap<&str, &str> = info
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let field = |name: &str| fields.get(name).copied().unwrap_or_default();
    expect_equal(
        "koma.exe CompanyName",
        field("CompanyName"),
        &identity.publisher,
    )?;
    expect_equal(
        "koma.exe ProductName",
        field("ProductName"),
        &identity.product_name,
    )?;
    let product_version = field("ProductVersion");
    ensure!(
        product_version.starts_with(version),
        "koma.exe ProductVersion is `{product_version}`, expected it to start with `{version}`"
    );
    run_checked(
        sys,
        "powershell",
        &["-NoProfile", "-Command", &runtime_check_script(&exe)],
    )
}

/// PowerShell that prints the program's version resource as `Key=Value` lines.
fn version_info_script(exe: &str) -> String {
    format!(
        "$v = (Get-Item -LiteralPath '{exe}').VersionInfo; 'CompanyName=' + $v.CompanyName; \
         'ProductName=' + $v.ProductName; 'ProductVersion=' + $v.ProductVersion"
    )
}

/// PowerShell that runs `exe --check-runtime` with `PATH` restricted to Windows system folders.
fn runtime_check_script(exe: &str) -> String {
    format!(
        "$ErrorActionPreference = 'Stop'; \
         $env:PATH = \"$env:SystemRoot\\System32;$env:SystemRoot\"; \
         $p = Start-Process -FilePath '{exe}' -ArgumentList '--check-runtime' -Wait -PassThru; \
         exit $p.ExitCode"
    )
}

/// The one file in [`OUT_DIR`] whose name ends with `suffix`, as a path.
fn only_file(sys: &dyn System, suffix: &str) -> anyhow::Result<String> {
    let names = sys
        .list_dir(OUT_DIR)
        .with_context(|| format!("cannot list {OUT_DIR}"))?;
    let found: Vec<&String> = names.iter().filter(|name| name.ends_with(suffix)).collect();
    match found.as_slice() {
        [name] => Ok(format!("{OUT_DIR}/{name}")),
        _ => bail!("expected one {suffix} in {OUT_DIR}, found {}", found.len()),
    }
}

/// Fails unless `actual`, trimmed, equals `expected`.
fn expect_equal(what: &str, actual: &str, expected: &str) -> anyhow::Result<()> {
    let actual = actual.trim();
    ensure!(
        actual == expected,
        "{what} is `{actual}`, expected `{expected}`"
    );
    Ok(())
}

/// Fails unless `actual` looks like a `--check-runtime` report for FFmpeg, libass and audio.
fn expect_runtime_report(what: &str, actual: &str) -> anyhow::Result<()> {
    let actual = actual.trim();
    ensure!(
        actual.contains("ffmpeg ") && actual.contains("libass=") && actual.contains("audio="),
        "{what} printed `{actual}`, expected ffmpeg, libass and audio runtime report"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const MANIFEST: &str = r#"[package.metadata.packager]
identifier = "io.example.koma"
productName = "Koma"
publisher = "Koma contributors"
"#;
    const P: &str = "target/packages";
    const S: &str = "target/package-libs";
    const DEB: &str = "target/packages/koma_0.1.0_amd64.deb";
    const DEB_BIN: &str = "target/packages/deb-check/usr/bin/koma";
    const APPIMAGE: &str = "target/packages/koma_0.1.0_x86_64.AppImage";
    const RUNTIME: &str = "/home/u/.cache/.cargo-packager/AppImage/runtime-x86_64";
    const SETUP: &str = "target/packages/koma_0.1.0_x64-setup.exe";
    const EXE: &str = r"C:\L\Koma\koma.exe";
    const ID: &str = "Developer ID Application: Example (TEAM123456)";
    const REPORT: &str =
        "ffmpeg avutil=61 avcodec=63 avformat=63; libass=0x1705000; audio=unavailable (none)\n";
    const DEPENDS: &str = "libasound2t64 | libasound2, libfontconfig1, libfreetype6, libharfbuzz0b, libfribidi0, libva2, libva-drm2, libdrm2\n";
    const LINUX_LIBS: [&str; 6] = [
        "libavutil.so.61",
        "libavcodec.so.63",
        "libavformat.so.63",
        "libswresample.so.7",
        "libdav1d.so.7",
        "libass.so.9",
    ];
    const MACOS_LIBS: [&str; 9] = [
        "libavutil.61.dylib",
        "libavcodec.63.dylib",
        "libavformat.63.dylib",
        "libswresample.7.dylib",
        "libdav1d.7.dylib",
        "libass.9.dylib",
        "libfreetype.6.dylib",
        "libharfbuzz.0.dylib",
        "libfribidi.0.dylib",
    ];
    const WINDOWS_LIBS: [&str; 9] = [
        "avutil-61.dll",
        "avcodec-63.dll",
        "avformat-63.dll",
        "swresample-7.dll",
        "dav1d.dll",
        "ass-9.dll",
        "freetype-6.dll",
        "harfbuzz.dll",
        "fribidi-0.dll",
    ];

    fn base() -> FakeSystem {
        FakeSystem::default()
            .with_ffmpeg_build()
            .with_file("crates/koma-app/Cargo.toml", MANIFEST)
    }

    fn linux() -> FakeSystem {
        let mut sys = base()
            .with_env("HOME", "/home/u")
            .with_file(DEB, "deb")
            .with_file(APPIMAGE, "appimage")
            .with_file(".ffmpeg/install/lib/libavcodec.so", "link")
            .with_file(".ffmpeg/install/lib/libavcodec.so.63.24.100", "full")
            .with_capture(&format!("dpkg-deb --field {DEB} Version"), "0.1.0\n")
            .with_capture(
                &format!("dpkg-deb --field {DEB} Maintainer"),
                "Koma contributors\n",
            )
            .with_capture(&format!("dpkg-deb --field {DEB} Depends"), DEPENDS)
            .with_capture(
                &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --version"),
                "Koma 0.1.0\n",
            )
            .with_capture(
                &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --check-runtime"),
                REPORT,
            )
            .with_capture(
                &format!("env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --version"),
                "Koma 0.1.0\n",
            )
            .with_capture(
                &format!(
                    "env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --check-runtime"
                ),
                REPORT,
            );
        for lib in LINUX_LIBS {
            sys = sys
                .with_file(&format!(".ffmpeg/install/lib/{lib}"), "so")
                .with_file(&format!("{DEB_CHECK_DIR}/usr/lib/koma/{lib}"), "so");
        }
        sys
    }

    fn macos() -> FakeSystem {
        let mut sys = base()
            .with_file("target/packages/Koma.app/Contents/MacOS/koma", "bin")
            .with_file(".ffmpeg/install/lib/libdav1d.dylib", "link")
            .with_file(".ffmpeg/install/lib/libdav1d.foo.dylib", "bad")
            .with_capture(
                "codesign -dv target/packages/Koma.app",
                "CodeDirectory v=20500 size=1 flags=0x10002(adhoc,runtime) hashes=1+7\n",
            )
            .with_capture(
                "env -u DYLD_LIBRARY_PATH target/packages/Koma.app/Contents/MacOS/koma --version",
                "Koma 0.1.0\n",
            )
            .with_capture(
                "env -u DYLD_LIBRARY_PATH target/packages/Koma.app/Contents/MacOS/koma --check-runtime",
                REPORT,
            );
        for lib in MACOS_LIBS {
            sys = sys.with_file(&format!(".ffmpeg/install/lib/{lib}"), "dylib");
        }
        sys
    }

    fn version_info_command(exe: &str) -> String {
        format!(
            "powershell -NoProfile -Command {}",
            version_info_script(exe)
        )
    }

    fn runtime_check_command(exe: &str) -> String {
        format!(
            "powershell -NoProfile -Command {}",
            runtime_check_script(exe)
        )
    }

    fn windows_info(company: &str) -> String {
        format!("CompanyName={company}\nProductName=Koma\nProductVersion=0.1.0\n")
    }

    fn windows() -> FakeSystem {
        let mut sys = base()
            .with_windows_root()
            .with_env("LOCALAPPDATA", r"C:\L")
            .with_file(SETUP, "setup")
            .with_file(EXE, "exe")
            .with_file(".ffmpeg/install/bin/unrelated.txt", "ignore")
            .with_file(".ffmpeg/install/bin/other.dll", "ignore")
            .with_capture(
                &version_info_command(EXE),
                &windows_info("Koma contributors"),
            );
        for dll in WINDOWS_LIBS {
            sys = sys
                .with_file(&format!(".ffmpeg/install/bin/{dll}"), "dll")
                .with_file(&format!(r"C:\L\Koma\{dll}"), "dll");
        }
        sys
    }

    fn package(os: HostOs, sys: &mut FakeSystem) -> anyhow::Result<()> {
        run_with(os, "0.1.0", &[], sys, &mut Vec::new())
    }

    fn error_of(os: HostOs, mut sys: FakeSystem) -> String {
        format!("{:#}", package(os, &mut sys).unwrap_err())
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn runtime_libraries_selects_only_sonames_on_linux() {
        let mut listing = strings(&[
            "libavcodec.so",
            "libavcodec.so.",
            "libavcodec.so.63.24.100",
            "libavcodec.so.abc",
            "libass.la",
        ]);
        listing.extend(strings(&LINUX_LIBS));
        assert_eq!(
            runtime_libraries(HostOs::Linux, &listing).unwrap(),
            strings(&LINUX_LIBS)
        );
    }

    #[test]
    fn runtime_libraries_selects_only_versioned_dylibs_on_macos() {
        let mut listing = strings(&[
            "libass.dylib",
            "libass..dylib",
            "libass.9.4.dylib",
            "libass.dev.dylib",
        ]);
        listing.extend(strings(&MACOS_LIBS));
        assert_eq!(
            runtime_libraries(HostOs::MacOs, &listing).unwrap(),
            strings(&MACOS_LIBS)
        );
    }

    #[test]
    fn runtime_libraries_matches_windows_dll_names_case_insensitively() {
        let listing = strings(&[
            "notadll.exe",
            "asset.dll",
            "AVUTIL-61.DLL",
            "avcodec-63.dll",
            "avformat-63.dll",
            "swresample-7.dll",
            "libdav1d.dll",
            "libass-9.dll",
            "freetype-6.dll",
            "harfbuzz.dll",
            "fribidi-0.dll",
        ]);
        assert_eq!(
            runtime_libraries(HostOs::Windows, &listing).unwrap(),
            strings(&[
                "AVUTIL-61.DLL",
                "avcodec-63.dll",
                "avformat-63.dll",
                "swresample-7.dll",
                "libdav1d.dll",
                "libass-9.dll",
                "freetype-6.dll",
                "harfbuzz.dll",
                "fribidi-0.dll",
            ])
        );
    }

    #[test]
    fn runtime_libraries_reports_every_missing_library() {
        for (os, needle) in [
            (HostOs::Linux, "libavcodec.so.<major>"),
            (HostOs::MacOs, "libfribidi.<major>.dylib"),
            (HostOs::Windows, "swresample*.dll"),
        ] {
            let error = runtime_libraries(os, &[]).unwrap_err().to_string();
            assert!(error.contains(needle), "{os:?}: {error}");
        }
    }

    #[test]
    fn run_fails_when_ffmpeg_is_not_ready() {
        let sys = FakeSystem::default().with_file("crates/koma-app/Cargo.toml", MANIFEST);
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("FFmpeg is"), "{error}");
    }

    #[test]
    fn identity_read_from_manifest() {
        assert_eq!(
            identity::read(&base()).unwrap(),
            identity::AppIdentity {
                identifier: "io.example.koma".into(),
                product_name: "Koma".into(),
                publisher: "Koma contributors".into(),
            }
        );
    }

    #[test]
    fn identity_read_names_each_missing_key() {
        for key in ["identifier", "productName", "publisher"] {
            let manifest = MANIFEST
                .lines()
                .filter(|line| !line.starts_with(key))
                .collect::<Vec<_>>()
                .join("\n");
            let sys = FakeSystem::default().with_file("crates/koma-app/Cargo.toml", &manifest);
            let error = identity::read(&sys).unwrap_err().to_string();
            assert!(
                error.contains(&format!("package.metadata.packager.{key}")),
                "{error}"
            );
        }
    }

    /// Runs the happy path once, then again with each of its commands failing; every run must fail.
    fn each_command_failure_stops(os: HostOs, happy: impl Fn() -> FakeSystem) {
        let mut sys = happy();
        package(os, &mut sys).unwrap();
        let commands: Vec<String> = sys
            .commands
            .into_iter()
            .filter(|command| !command.starts_with('['))
            .collect();
        assert!(commands.len() >= 5);
        for command in &commands {
            let mut failing = happy()
                .with_run(command, false, 0)
                .with_failed_capture(command, "boom");
            assert!(package(os, &mut failing).is_err(), "{command}");
        }
    }

    #[test]
    fn each_command_failure_stops_linux() {
        each_command_failure_stops(HostOs::Linux, linux);
    }

    #[test]
    fn each_command_failure_stops_macos() {
        each_command_failure_stops(HostOs::MacOs, || {
            macos().with_env("KOMA_MACOS_SIGNING_IDENTITY", ID)
        });
    }

    #[test]
    fn each_command_failure_stops_windows() {
        each_command_failure_stops(HostOs::Windows, windows);
    }

    #[test]
    fn version_info_script_reads_the_installed_program() {
        let script = version_info_script(EXE);
        assert!(script.starts_with(&format!(
            "$v = (Get-Item -LiteralPath '{EXE}').VersionInfo;"
        )));
        for key in ["CompanyName", "ProductName", "ProductVersion"] {
            assert!(script.contains(&format!("'{key}=' + $v.{key}")), "{key}");
        }
    }

    #[test]
    fn runtime_check_script_restricts_path() {
        let script = runtime_check_script(EXE);
        assert!(
            script.contains("$ErrorActionPreference = 'Stop'"),
            "{script}"
        );
        assert!(
            script.contains(r#"$env:PATH = "$env:SystemRoot\System32;$env:SystemRoot""#),
            "{script}"
        );
        assert!(script.contains("--check-runtime"), "{script}");
        assert!(script.contains(EXE), "{script}");
    }

    #[test]
    fn windows_product_name_mismatch_fails() {
        let info = "CompanyName=Koma contributors\nProductName=Other\nProductVersion=0.1.0\n";
        let sys = windows().with_capture(&version_info_command(EXE), info);
        assert!(error_of(HostOs::Windows, sys).contains("ProductName"));
    }

    #[test]
    fn windows_without_localappdata_fails() {
        let mut sys = base().with_windows_root().with_file(SETUP, "setup");
        for dll in WINDOWS_LIBS {
            sys = sys.with_file(&format!(".ffmpeg/install/bin/{dll}"), "dll");
        }
        assert!(error_of(HostOs::Windows, sys).contains("LOCALAPPDATA"));
    }

    #[test]
    fn windows_missing_bundled_dll_fails() {
        let mut sys = base()
            .with_windows_root()
            .with_env("LOCALAPPDATA", r"C:\L")
            .with_file(SETUP, "setup")
            .with_file(EXE, "exe");
        for dll in WINDOWS_LIBS {
            sys = sys.with_file(&format!(".ffmpeg/install/bin/{dll}"), "dll");
        }
        let error = error_of(HostOs::Windows, sys);
        assert!(error.contains("avutil-61.dll"), "{error}");
    }

    #[test]
    fn identity_read_fails_without_manifest() {
        assert!(identity::read(&FakeSystem::default()).is_err());
    }

    #[test]
    fn identity_read_rejects_invalid_toml() {
        let sys = FakeSystem::default().with_file("crates/koma-app/Cargo.toml", "[package");
        assert!(identity::read(&sys).is_err());
    }

    #[test]
    fn package_clears_previous_outputs_and_stage_dir() {
        let mut sys = linux();
        package(HostOs::Linux, &mut sys).unwrap();
        assert_eq!(
            sys.commands[..4],
            [
                format!("[remove] {P}"),
                format!("[mkdir] {P}"),
                format!("[remove] {S}"),
                format!("[mkdir] {S}"),
            ]
        );
    }

    #[test]
    fn linux_flow_stages_libs_and_verifies_both_packages() {
        let mut sys = linux();
        package(HostOs::Linux, &mut sys).unwrap();
        let mut expected = vec![
            format!("[remove] {P}"),
            format!("[mkdir] {P}"),
            format!("[remove] {S}"),
            format!("[mkdir] {S}"),
        ];
        for lib in LINUX_LIBS {
            expected.push(format!("[copy] .ffmpeg/install/lib/{lib} {S}/{lib}"));
        }
        expected.extend([
            "[env] FFMPEG_DIR=/ws/.ffmpeg/install".to_owned(),
            "[env] LD_LIBRARY_PATH=/ws/.ffmpeg/install/lib".to_owned(),
            "cargo build --release --locked -p koma-app".to_owned(),
            format!(
                "env -u LD_LIBRARY_PATH LDAI_RUNTIME_FILE={RUNTIME} APPIMAGE_EXTRACT_AND_RUN=1 cargo packager --release -p koma-app --out-dir {P} --formats deb,appimage"
            ),
            format!("dpkg-deb --field {DEB} Version"),
            format!("dpkg-deb --field {DEB} Maintainer"),
            format!("dpkg-deb --field {DEB} Depends"),
            format!("dpkg-deb -x {DEB} {DEB_CHECK_DIR}"),
            format!("env -u LD_LIBRARY_PATH {DEB_BIN} --version"),
            format!("env -u LD_LIBRARY_PATH {DEB_BIN} --check-runtime"),
            format!("[remove] {DEB_CHECK_DIR}"),
            format!("env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --version"),
            format!("env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --check-runtime"),
        ]);
        assert_eq!(sys.commands, expected);
    }

    #[test]
    fn deb_version_mismatch_fails() {
        let sys = linux().with_capture(&format!("dpkg-deb --field {DEB} Version"), "0.0.9\n");
        let error = error_of(HostOs::Linux, sys);
        assert!(
            error.contains("Version") && error.contains("0.0.9"),
            "{error}"
        );
    }

    #[test]
    fn deb_maintainer_mismatch_fails() {
        let sys = linux().with_capture(&format!("dpkg-deb --field {DEB} Maintainer"), "\n");
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("Maintainer"), "{error}");
    }

    #[test]
    fn deb_missing_depends_fails() {
        let sys = linux().with_capture(&format!("dpkg-deb --field {DEB} Depends"), "libdrm2\n");
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("libasound2t64 | libasound2"), "{error}");
    }

    #[test]
    fn deb_missing_bundled_library_fails() {
        let mut sys = base()
            .with_env("HOME", "/home/u")
            .with_file(DEB, "deb")
            .with_capture(&format!("dpkg-deb --field {DEB} Version"), "0.1.0\n")
            .with_capture(
                &format!("dpkg-deb --field {DEB} Maintainer"),
                "Koma contributors\n",
            )
            .with_capture(&format!("dpkg-deb --field {DEB} Depends"), DEPENDS);
        for lib in LINUX_LIBS {
            sys = sys.with_file(&format!(".ffmpeg/install/lib/{lib}"), "so");
        }
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("usr/lib/koma/libavutil.so.61"), "{error}");
    }

    #[test]
    fn deb_wrong_version_output_fails() {
        let sys = linux().with_capture(
            &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --version"),
            "Koma 0.0.9\n",
        );
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("Koma 0.0.9"), "{error}");
    }

    #[test]
    fn deb_bad_runtime_report_fails() {
        let sys = linux().with_capture(
            &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --check-runtime"),
            "broken\n",
        );
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("runtime report"), "{error}");
    }

    #[test]
    fn appimage_bad_runtime_report_fails() {
        for bad in ["ffmpeg ok\n", "ffmpeg ok; libass=0x1705000\n"] {
            let sys = linux().with_capture(
                &format!(
                    "env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --check-runtime"
                ),
                bad,
            );
            let error = error_of(HostOs::Linux, sys);
            assert!(error.contains("runtime report"), "{bad}: {error}");
        }
    }

    #[test]
    fn two_debs_fail_verification() {
        let sys = linux().with_file("target/packages/koma_0.0.9_amd64.deb", "old");
        let error = error_of(HostOs::Linux, sys);
        assert!(error.contains("one .deb") && error.contains('2'), "{error}");
    }

    #[test]
    fn missing_appimage_fails_verification() {
        let mut sys = base()
            .with_env("HOME", "/home/u")
            .with_file(DEB, "deb")
            .with_capture(&format!("dpkg-deb --field {DEB} Version"), "0.1.0\n")
            .with_capture(
                &format!("dpkg-deb --field {DEB} Maintainer"),
                "Koma contributors\n",
            )
            .with_capture(&format!("dpkg-deb --field {DEB} Depends"), DEPENDS)
            .with_capture(
                &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --version"),
                "Koma 0.1.0\n",
            )
            .with_capture(
                &format!("env -u LD_LIBRARY_PATH {DEB_BIN} --check-runtime"),
                REPORT,
            );
        for lib in LINUX_LIBS {
            sys = sys
                .with_file(&format!(".ffmpeg/install/lib/{lib}"), "so")
                .with_file(&format!("{DEB_CHECK_DIR}/usr/lib/koma/{lib}"), "so");
        }
        let error = error_of(HostOs::Linux, sys);
        assert!(
            error.contains("one .AppImage") && error.contains('0'),
            "{error}"
        );
    }

    #[test]
    fn appimage_wrong_version_fails() {
        let sys = linux().with_capture(
            &format!("env -u LD_LIBRARY_PATH APPIMAGE_EXTRACT_AND_RUN=1 {APPIMAGE} --version"),
            "Koma 0.0.9\n",
        );
        let error = error_of(HostOs::Linux, sys);
        assert!(
            error.contains("Koma 0.0.9") && error.contains("Koma 0.1.0"),
            "{error}"
        );
    }

    #[test]
    fn failing_build_stops_before_packaging() {
        let mut sys = linux().with_run("cargo build --release --locked -p koma-app", false, 0);
        assert!(package(HostOs::Linux, &mut sys).is_err());
        assert_eq!(
            sys.commands.last().map(String::as_str),
            Some("cargo build --release --locked -p koma-app")
        );
    }

    #[test]
    fn every_failing_step_stops_packaging() {
        let with_files = |mut sys: FakeSystem, dir: &str, files: &[&str]| {
            for file in files {
                sys = sys.with_file(&format!("{dir}/{file}"), "lib");
            }
            sys
        };
        let linux_no_home = with_files(base(), ".ffmpeg/install/lib", &LINUX_LIBS);
        let macos_no_codesign = with_files(base(), ".ffmpeg/install/lib", &MACOS_LIBS)
            .with_file("target/packages/Koma.app/Contents/MacOS/koma", "bin");
        let windows_no_setup = with_files(
            base().with_windows_root(),
            ".ffmpeg/install/bin",
            &WINDOWS_LIBS,
        );
        let cases = [
            (HostOs::Linux, FakeSystem::default()),
            (HostOs::Linux, FakeSystem::default().with_ffmpeg_build()),
            (HostOs::Linux, linux().with_unwritable(P)),
            (HostOs::Linux, linux().with_unwritable(S)),
            (
                HostOs::Linux,
                linux().with_unreadable(".ffmpeg/install/lib"),
            ),
            (HostOs::Linux, linux().with_unreadable(P)),
            (
                HostOs::Linux,
                linux().with_unwritable(&format!("{S}/libavutil.so.61")),
            ),
            (HostOs::Linux, linux().with_unwritable(DEB_CHECK_DIR)),
            (HostOs::Linux, linux_no_home),
            (HostOs::Linux, base()),
            (
                HostOs::MacOs,
                macos().with_unwritable("target/packages/Koma.app/Contents/Frameworks"),
            ),
            (
                HostOs::MacOs,
                macos().with_unwritable(
                    "target/packages/Koma.app/Contents/Frameworks/libavutil.61.dylib",
                ),
            ),
            (HostOs::MacOs, macos_no_codesign),
            (HostOs::MacOs, base()),
            (HostOs::Windows, base()),
            (HostOs::Windows, windows_no_setup),
            (
                HostOs::Windows,
                base()
                    .with_windows_root()
                    .with_env("LOCALAPPDATA", r"C:\L")
                    .with_file(SETUP, "s"),
            ),
        ];
        for (os, mut sys) in cases {
            assert!(package(os, &mut sys).is_err(), "{os:?}");
        }
    }

    #[test]
    fn macos_flow_copies_and_signs_dylibs_inside_out() {
        let mut sys = macos();
        package(HostOs::MacOs, &mut sys).unwrap();
        let mut expected = vec![
            format!("[remove] {P}"),
            format!("[mkdir] {P}"),
            format!("[remove] {S}"),
            format!("[mkdir] {S}"),
            "[env] FFMPEG_DIR=/ws/.ffmpeg/install".to_owned(),
            "[env] DYLD_LIBRARY_PATH=/ws/.ffmpeg/install/lib".to_owned(),
            "cargo build --release --locked -p koma-app".to_owned(),
            format!("cargo packager --release -p koma-app --out-dir {P} --formats app"),
            format!("[mkdir] {P}/Koma.app/Contents/Frameworks"),
        ];
        for lib in MACOS_LIBS {
            expected.push(format!(
                "[copy] .ffmpeg/install/lib/{lib} {P}/Koma.app/Contents/Frameworks/{lib}"
            ));
            expected.push(format!(
                "codesign --force --options runtime --timestamp=none --sign - {P}/Koma.app/Contents/Frameworks/{lib}"
            ));
        }
        expected.extend([
            format!(
                "codesign --force --options runtime --entitlements crates/koma-app/macos/entitlements.plist --timestamp=none --sign - {P}/Koma.app"
            ),
            format!("codesign --verify --deep --strict --verbose=2 {P}/Koma.app"),
            format!("codesign -dv {P}/Koma.app"),
            format!("env -u DYLD_LIBRARY_PATH {P}/Koma.app/Contents/MacOS/koma --version"),
            format!("env -u DYLD_LIBRARY_PATH {P}/Koma.app/Contents/MacOS/koma --check-runtime"),
            format!(
                "hdiutil create -volname Koma -srcfolder {P}/Koma.app -ov -format UDZO {P}/Koma_0.1.0_aarch64.dmg"
            ),
        ]);
        assert_eq!(sys.commands, expected);
    }

    #[test]
    fn empty_signing_identity_signs_ad_hoc() {
        let mut sys = macos().with_env("KOMA_MACOS_SIGNING_IDENTITY", "");
        package(HostOs::MacOs, &mut sys).unwrap();
        assert!(
            sys.commands
                .iter()
                .any(|c| c.contains("--timestamp=none --sign -"))
        );
        assert!(!sys.commands.iter().any(|c| c.contains("--sign  ")));
    }

    #[test]
    fn macos_flow_signs_dylibs_app_and_dmg_with_identity() {
        let mut sys = macos().with_env("KOMA_MACOS_SIGNING_IDENTITY", ID);
        package(HostOs::MacOs, &mut sys).unwrap();
        assert!(sys.commands.iter().any(|c| c == &format!(
            "codesign --force --options runtime --timestamp --sign {ID} {P}/Koma.app/Contents/Frameworks/libavutil.61.dylib"
        )));
        assert!(sys.commands.iter().any(|c| c == &format!(
            "codesign --force --options runtime --entitlements crates/koma-app/macos/entitlements.plist --timestamp --sign {ID} {P}/Koma.app"
        )));
        assert_eq!(
            sys.commands.last().unwrap(),
            &format!("codesign --force --sign {ID} --timestamp {P}/Koma_0.1.0_aarch64.dmg")
        );
    }

    #[test]
    fn macos_without_hardened_runtime_fails() {
        let sys = macos().with_capture(
            "codesign -dv target/packages/Koma.app",
            "CodeDirectory v=20500 size=1 flags=0x2(adhoc) hashes=1+7\n",
        );
        let error = error_of(HostOs::MacOs, sys);
        assert!(error.contains("hardened runtime"), "{error}");
    }

    #[test]
    fn macos_bad_runtime_report_fails() {
        let sys = macos().with_capture(
            "env -u DYLD_LIBRARY_PATH target/packages/Koma.app/Contents/MacOS/koma --check-runtime",
            "broken\n",
        );
        let error = error_of(HostOs::MacOs, sys);
        assert!(error.contains("runtime report"), "{error}");
    }

    #[test]
    fn macos_wrong_version_fails() {
        let sys = macos().with_capture(
            "env -u DYLD_LIBRARY_PATH target/packages/Koma.app/Contents/MacOS/koma --version",
            "Koma 0.0.9\n",
        );
        assert!(error_of(HostOs::MacOs, sys).contains("Koma 0.0.9"));
    }

    #[test]
    fn windows_flow_stages_dlls_installs_silently_and_checks_runtime() {
        let mut sys = windows();
        package(HostOs::Windows, &mut sys).unwrap();
        let mut expected = vec![
            format!("[remove] {P}"),
            format!("[mkdir] {P}"),
            format!("[remove] {S}"),
            format!("[mkdir] {S}"),
        ];
        for dll in WINDOWS_LIBS {
            expected.push(format!("[copy] .ffmpeg/install/bin/{dll} {S}/{dll}"));
        }
        expected.extend([
            r"[env] FFMPEG_DIR=C:\ws\.ffmpeg\install".to_owned(),
            r"[env] PATH=C:\ws\.ffmpeg\install\bin".to_owned(),
            "cargo build --release --locked -p koma-app".to_owned(),
            format!("cargo packager --release -p koma-app --out-dir {P} --formats nsis"),
            format!(
                "powershell -NoProfile -Command $p = Start-Process -FilePath '{SETUP}' -ArgumentList '/S' -Wait -PassThru; exit $p.ExitCode"
            ),
            version_info_command(EXE),
            runtime_check_command(EXE),
        ]);
        assert_eq!(sys.commands, expected);
    }

    #[test]
    fn windows_metadata_mismatch_fails() {
        let sys = windows().with_capture(&version_info_command(EXE), &windows_info("Someone else"));
        let error = error_of(HostOs::Windows, sys);
        assert!(
            error.contains("CompanyName") && error.contains("Someone else"),
            "{error}"
        );
    }

    #[test]
    fn windows_product_version_must_start_with_version() {
        let info = "CompanyName=Koma contributors\nProductName=Koma\nProductVersion=0.0.9\n";
        let sys = windows().with_capture(&version_info_command(EXE), info);
        assert!(error_of(HostOs::Windows, sys).contains("ProductVersion"));
    }

    #[test]
    fn windows_missing_install_fails() {
        let mut sys = base()
            .with_windows_root()
            .with_env("LOCALAPPDATA", r"C:\L")
            .with_file(SETUP, "setup");
        for dll in WINDOWS_LIBS {
            sys = sys.with_file(&format!(".ffmpeg/install/bin/{dll}"), "dll");
        }
        let error = error_of(HostOs::Windows, sys);
        assert!(error.contains(EXE), "{error}");
    }

    #[test]
    fn run_seeds_the_pinned_tools() {
        let mut sys = linux();
        let error = run(HostOs::Linux, "0.1.0", &mut sys, &mut Vec::new())
            .unwrap_err()
            .to_string();
        assert!(error.contains("https://github.com/"), "{error}");
    }
}
