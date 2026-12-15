//! `cargo xtask ffmpeg build`: builds FFmpeg 9.1 and its dependencies from the pinned sources into
//! `.ffmpeg/install` (spec: 2026-12-09-koma-ffmpeg-step3-design.md).
//!
//! The decisions (commands, checks) live in [`super::recipe`]; this module only runs them in order.

use super::pins::{Archive, PINS_PATH, Pins, parse_pins, stamp};
use super::recipe::{
    BUILD, DOWNLOADS, INSTALL, SRC, STAMP, Step, clean_bindings_steps, component_problems,
    config_problems, dav1d_dylib_name, dav1d_install_name_step, dav1d_steps, ffmpeg_steps, in_dir,
    link_check, link_problem, msys_path, required_tools, run_path_check, run_path_problem, shell,
    vulkan_headers_steps, vulkan_pc, zlib_static_name, zlib_steps,
};
use crate::system::{System, remove_dir_if_present, run_checked, stdout_of};
use crate::tools::{HostOs, sha256_hex};
use anyhow::{Context, bail};
use std::io::Write;

/// Where MSYS2 is installed unless `KOMA_MSYS2` says otherwise.
const DEFAULT_MSYS2_ROOT: &str = r"C:\msys64";

/// Builds FFmpeg unless the installed build is current; prints `[ok]` or `[FAILED]` and returns whether it worked.
///
/// # Errors
/// Never fails: every problem is reported as a `[FAILED]` line and `false`. The `Result` keeps the signature of
/// the other commands.
#[allow(clippy::unnecessary_wraps)] // same signature as the other commands, which can fail with an error
pub fn build(os: HostOs, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    match try_build(os, sys) {
        Ok(message) => {
            let _ = writeln!(out, "[ok] ffmpeg: {message}");
            Ok(true)
        }
        Err(error) => {
            let _ = writeln!(out, "[FAILED] ffmpeg: {error:#}");
            Ok(false)
        }
    }
}

fn try_build(os: HostOs, sys: &mut dyn System) -> anyhow::Result<String> {
    let root = sys.absolute("");
    if root.chars().any(char::is_whitespace) {
        bail!(
            "the workspace path {root} contains whitespace; FFmpeg's configure splits pkg-config flags at spaces, so clone Koma to a path without whitespace"
        );
    }
    let pins_text = sys
        .read_to_string(PINS_PATH)
        .with_context(|| format!("cannot read {PINS_PATH}"))?;
    let wanted = stamp(&pins_text);
    if sys.read_to_string(STAMP).is_ok_and(|have| have == wanted) {
        return Ok("up to date".to_owned());
    }
    let pins = parse_pins(&pins_text)?;
    let msys2_root = sys
        .env_var("KOMA_MSYS2")
        .unwrap_or_else(|| DEFAULT_MSYS2_ROOT.to_owned());
    let sh = shell(os, &msys2_root);
    check_tools(os, sys, &root, &msys2_root)?;

    for folder in [SRC, BUILD, INSTALL] {
        remove_dir_if_present(sys, folder).with_context(|| format!("cannot remove {folder}"))?;
    }
    sys.create_dir_all(DOWNLOADS)
        .with_context(|| format!("cannot create {DOWNLOADS}"))?;
    let mut archives = vec![&pins.ffmpeg, &pins.dav1d];
    if os == HostOs::Windows {
        archives.push(&pins.zlib);
    }
    if os == HostOs::Linux {
        archives.push(&pins.vulkan_headers);
    }
    for archive in &archives {
        fetch(sys, archive)?;
    }
    sys.create_dir_all(SRC)
        .with_context(|| format!("cannot create {SRC}"))?;
    let tar = match os {
        HostOs::Windows => format!(r"{msys2_root}\usr\bin\tar.exe"),
        HostOs::Linux | HostOs::MacOs => "tar".to_owned(),
    };
    for archive in &archives {
        let file = format!("{DOWNLOADS}/{}", archive.file_name());
        run_checked(sys, &tar, &[archive.tar_extract_flag(), &file, "-C", SRC])?;
    }

    if os == HostOs::Windows {
        sys.set_child_env("MSYSTEM", "MSYS");
        sys.set_child_env("MSYS2_PATH_TYPE", "inherit");
        sys.set_child_env("CHERE_INVOKING", "1");
        run_steps(sys, &zlib_steps(&pins, &root))?;
        copy_zlib_static_library(sys)?;
    }
    let pkg_config = sys.absolute(&format!("{INSTALL}/lib/pkgconfig"));
    let pkg_config = if os == HostOs::Windows {
        msys_path(&pkg_config)
    } else {
        pkg_config
    };
    sys.set_child_env("PKG_CONFIG_PATH", &pkg_config);
    if os == HostOs::Linux {
        install_vulkan_headers(sys, &pins, &root)?;
    }
    run_steps(sys, &dav1d_steps(&pins, &root))?;
    if os == HostOs::MacOs {
        set_dav1d_install_name(sys, &root)?;
    }
    let jobs = sys.parallelism();
    run_steps(sys, &ffmpeg_steps(os, &pins, &root, jobs, &sh))?;

    verify(os, &pins, sys, &root)?;
    // cargo keeps bindings generated from the old headers. The output is captured and dropped: a failure only
    // means the package is not in the build, and its error message would mislead in the log.
    for step in clean_bindings_steps() {
        let _ = sys.capture(&step.program, &step.args);
    }
    sys.write(STAMP, &wanted)
        .with_context(|| format!("cannot write {STAMP}"))?;
    let version = pins
        .ffmpeg
        .folder()
        .strip_prefix("ffmpeg-")
        .unwrap_or(pins.ffmpeg.folder());
    Ok(format!("built FFmpeg {version} into {INSTALL}"))
}

/// Whether `program args` starts and exits successfully.
fn answers(sys: &mut dyn System, program: &str, args: &[String]) -> bool {
    sys.capture(program, args)
        .is_ok_and(|captured| captured.success)
}

/// Fails with one line naming every missing tool and how to install it.
fn check_tools(
    os: HostOs,
    sys: &mut dyn System,
    root: &str,
    msys2_root: &str,
) -> anyhow::Result<()> {
    let mut missing = Vec::new();
    for tool in required_tools(os) {
        if !answers(sys, tool.program, &[tool.version_arg.to_owned()]) {
            missing.push(format!("{} ({})", tool.program, tool.hint));
        }
    }
    if os == HostOs::Windows {
        let sh = shell(os, msys2_root);
        if sys.exists(&sh.program) {
            for program in ["make", "nasm", "pkgconf"] {
                let step = in_dir(
                    &sh,
                    &msys_path(root),
                    &[program.to_owned(), "--version".to_owned()],
                );
                if !answers(sys, &step.program, &step.args) {
                    missing.push(format!("{program} (in MSYS2: pacman -S {program})"));
                }
            }
        } else {
            missing.push(format!(
                "MSYS2 bash at {} (install MSYS2 or set KOMA_MSYS2)",
                sh.program
            ));
        }
        let link = format!(r"{msys2_root}\usr\bin\link.exe");
        if sys.exists(&link) {
            missing.push(format!("{link} hides MSVC's link.exe (rename it)"));
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        bail!("missing tools: {}", missing.join("; "))
    }
}

/// The SHA-256 of a file, or `None` when it cannot be read.
fn hash_of(sys: &dyn System, path: &str) -> Option<String> {
    sys.read_bytes(path).ok().map(|bytes| sha256_hex(&bytes))
}

/// Makes sure `DOWNLOADS/<file>` holds the archive: reuses a file with the right hash, else downloads it.
fn fetch(sys: &mut dyn System, archive: &Archive) -> anyhow::Result<()> {
    let path = format!("{DOWNLOADS}/{}", archive.file_name());
    if hash_of(sys, &path).is_some_and(|hash| hash == archive.sha256) {
        return Ok(());
    }
    run_checked(
        sys,
        "curl",
        &["-fsSL", "--retry", "3", "-o", &path, &archive.url],
    )?;
    let actual = hash_of(sys, &path).unwrap_or_else(|| "(unreadable)".to_owned());
    if actual != archive.sha256 {
        bail!(
            "{} has SHA-256 {actual}, expected {}",
            archive.file_name(),
            archive.sha256
        );
    }
    Ok(())
}

fn run_steps(sys: &mut dyn System, steps: &[Step]) -> anyhow::Result<()> {
    for step in steps {
        let args: Vec<&str> = step.args.iter().map(String::as_str).collect();
        run_checked(sys, &step.program, &args)?;
    }
    Ok(())
}

/// Meson gives dav1d's dylib an absolute install name; FFmpeg would record it, so set an `@rpath` one first.
fn set_dav1d_install_name(sys: &mut dyn System, root: &str) -> anyhow::Result<()> {
    let lib = format!("{INSTALL}/lib");
    let listing = sys
        .list_dir(&lib)
        .with_context(|| format!("cannot list {lib}"))?;
    let Some(name) = dav1d_dylib_name(&listing) else {
        bail!("dav1d installed no versioned dylib in {lib}");
    };
    run_steps(sys, &[dav1d_install_name_step(root, &name)])
}

/// FFmpeg's configure looks for `z.lib`; zlib installs its static library under another name.
fn copy_zlib_static_library(sys: &mut dyn System) -> anyhow::Result<()> {
    let lib = format!("{INSTALL}/lib");
    let listing = sys
        .list_dir(&lib)
        .with_context(|| format!("cannot list {lib}"))?;
    let Some(name) = zlib_static_name(&listing) else {
        bail!("zlib installed no static library in {lib}");
    };
    sys.copy(&format!("{lib}/{name}"), &format!("{lib}/z.lib"))
        .with_context(|| format!("cannot copy {name} to z.lib"))
}

/// Installs the pinned Khronos Vulkan 1.4 headers and a matching `vulkan.pc` into `.ffmpeg/install` (Linux only).
fn install_vulkan_headers(sys: &mut dyn System, pins: &Pins, root: &str) -> anyhow::Result<()> {
    let include_dir = format!("{INSTALL}/include");
    sys.create_dir_all(&include_dir)
        .with_context(|| format!("cannot create {include_dir}"))?;
    let pkgconfig_dir = format!("{INSTALL}/lib/pkgconfig");
    sys.create_dir_all(&pkgconfig_dir)
        .with_context(|| format!("cannot create {pkgconfig_dir}"))?;
    run_steps(sys, &vulkan_headers_steps(pins, root))?;
    let pc_path = format!("{pkgconfig_dir}/vulkan.pc");
    let install_abs = sys.absolute(INSTALL);
    sys.write(&pc_path, &vulkan_pc(&install_abs))
        .with_context(|| format!("cannot write {pc_path}"))?;
    Ok(())
}

/// Checks the configuration and, where there is one, how the built library finds its dependencies.
fn verify(os: HostOs, pins: &Pins, sys: &mut dyn System, root: &str) -> anyhow::Result<()> {
    let config_path = format!("{SRC}/{}/config.h", pins.ffmpeg.folder());
    let config = sys
        .read_to_string(&config_path)
        .with_context(|| format!("cannot read {config_path}"))?;
    let mut problems = config_problems(os, &config);
    let components_path = format!("{SRC}/{}/config_components.h", pins.ffmpeg.folder());
    let components = sys
        .read_to_string(&components_path)
        .with_context(|| format!("cannot read {components_path}"))?;
    problems.extend(component_problems(os, &components));
    if !problems.is_empty() {
        bail!("{}", problems.join("; "));
    }
    if let Some(check) = link_check(os, root) {
        let args: Vec<&str> = check.args.iter().map(String::as_str).collect();
        let output = stdout_of(sys, &check.program, &args)?;
        if let Some(problem) = link_problem(os, &output) {
            bail!("{problem}");
        }
    }
    if let Some(check) = run_path_check(os, root) {
        let args: Vec<&str> = check.args.iter().map(String::as_str).collect();
        let output = stdout_of(sys, &check.program, &args)?;
        if let Some(problem) = run_path_problem(os, &output) {
            bail!("{problem}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // test code: a failed unwrap is a failed test
    use super::*;
    use crate::fake_system::FakeSystem;
    use crate::ffmpeg::recipe::{
        Step, clean_bindings_steps, dav1d_steps, ffmpeg_steps, link_check, required_tools,
        run_path_check, shell, zlib_steps,
    };
    use crate::tools::sha256_hex;

    const REAL_PINS: &str = include_str!("../../ffmpeg.toml");
    const MSYS: &str = r"C:\msys64";
    const GOOD_RUNPATH: &str = " 0x000000000000001d (RUNPATH)  Library runpath: [$ORIGIN]\n";

    fn pins_text() -> String {
        let real = parse_pins(REAL_PINS).unwrap();
        REAL_PINS
            .replace(&real.ffmpeg.sha256, &sha256_hex(b"ffmpeg archive"))
            .replace(&real.dav1d.sha256, &sha256_hex(b"dav1d archive"))
            .replace(&real.zlib.sha256, &sha256_hex(b"zlib archive"))
            .replace(
                &real.vulkan_headers.sha256,
                &sha256_hex(b"vulkan headers archive"),
            )
    }

    fn pins() -> Pins {
        parse_pins(&pins_text()).unwrap()
    }

    fn line(step: &Step) -> String {
        std::iter::once(step.program.clone())
            .chain(step.args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn lines(steps: &[Step]) -> Vec<String> {
        steps.iter().map(line).collect()
    }

    fn config_h(os: HostOs) -> String {
        let threads = if os == HostOs::Windows {
            "HAVE_W32THREADS"
        } else {
            "HAVE_PTHREADS"
        };
        let linux_hw = if os == HostOs::Linux {
            "#define CONFIG_VULKAN 1\n#define CONFIG_VULKAN_1_4 1\n#define CONFIG_VAAPI 1\n#define CONFIG_LIBDRM 1\n"
        } else {
            ""
        };
        format!(
            "#define CONFIG_LIBDAV1D 1\n#define CONFIG_ZLIB 1\n#define CONFIG_SWRESAMPLE 1\n#define {threads} 1\n{linux_hw}#define FFMPEG_LICENSE \"LGPL version 2.1 or later\"\n"
        )
    }

    fn config_components_h(os: HostOs) -> String {
        let linux_hw = if os == HostOs::Linux {
            concat!(
                "#define CONFIG_H264_VULKAN_HWACCEL 1\n",
                "#define CONFIG_HEVC_VULKAN_HWACCEL 1\n",
                "#define CONFIG_AV1_VULKAN_HWACCEL 1\n",
                "#define CONFIG_VP9_VULKAN_HWACCEL 1\n",
                "#define CONFIG_H264_VAAPI_HWACCEL 1\n",
                "#define CONFIG_HEVC_VAAPI_HWACCEL 1\n",
                "#define CONFIG_AV1_VAAPI_HWACCEL 1\n",
                "#define CONFIG_VP9_VAAPI_HWACCEL 1\n",
            )
        } else {
            ""
        };
        format!("#define CONFIG_OPUS_DECODER 1\n{linux_hw}")
    }

    fn in_shell(program: &str) -> Step {
        let sh = shell(HostOs::Windows, MSYS);
        crate::ffmpeg::recipe::in_dir(&sh, "/c/ws", &[program.to_owned(), "--version".to_owned()])
    }

    /// A system where every tool answers, except those in "skip"; no downloads, no build products.
    fn tools_ready(os: HostOs, skip: &[&str]) -> FakeSystem {
        let mut sys = FakeSystem::default().with_file(PINS_PATH, &pins_text());
        if os == HostOs::Windows {
            sys = sys
                .with_windows_root()
                .with_file(&format!(r"{MSYS}\usr\bin\bash.exe"), "");
            for program in ["make", "nasm", "pkgconf"] {
                if !skip.contains(&program) {
                    sys = sys.with_capture(&line(&in_shell(program)), "");
                }
            }
        }
        for tool in required_tools(os) {
            if !skip.contains(&tool.program) {
                sys = sys.with_capture(&format!("{} {}", tool.program, tool.version_arg), "");
            }
        }
        sys
    }

    fn with_downloads(mut sys: FakeSystem, os: HostOs) -> FakeSystem {
        let pins = pins();
        sys = sys
            .with_file(
                &format!("{DOWNLOADS}/{}", pins.ffmpeg.file_name()),
                "ffmpeg archive",
            )
            .with_file(
                &format!("{DOWNLOADS}/{}", pins.dav1d.file_name()),
                "dav1d archive",
            );
        if os == HostOs::Windows {
            sys = sys.with_file(
                &format!("{DOWNLOADS}/{}", pins.zlib.file_name()),
                "zlib archive",
            );
        }
        if os == HostOs::Linux {
            sys = sys.with_file(
                &format!("{DOWNLOADS}/{}", pins.vulkan_headers.file_name()),
                "vulkan headers archive",
            );
        }
        sys
    }

    /// Everything a successful build needs, with the downloads in place.
    fn complete(os: HostOs) -> FakeSystem {
        let mut sys = with_downloads(tools_ready(os, &[]), os)
            .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &config_h(os))
            .with_file(
                &format!("{SRC}/ffmpeg-9.1/config_components.h"),
                &config_components_h(os),
            );
        match os {
            HostOs::Linux => {
                let check = link_check(os, "/ws").unwrap();
                sys = sys.with_capture(&line(&check), GOOD_RUNPATH);
            }
            HostOs::MacOs => {
                let check = link_check(os, "/ws").unwrap();
                let run_path = run_path_check(os, "/ws").unwrap();
                sys = sys
                    .with_capture(&line(&run_path), "Load command 9\n          cmd LC_RPATH\n      cmdsize 32\n         path @loader_path (offset 12)\n")
                    .with_capture(
                        &line(&check),
                        "libavcodec.dylib:\n\t@rpath/libavcodec.61.dylib (compatibility version 61.0.0)\n\t@rpath/libdav1d.7.dylib (compatibility version 7.0.0)\n",
                    )
                    .with_file(&format!("{INSTALL}/lib/libdav1d.dylib"), "link")
                    .with_file(&format!("{INSTALL}/lib/libdav1d.7.dylib"), "dylib");
            }
            HostOs::Windows => {
                sys = sys.with_file(&format!("{INSTALL}/lib/zlibstatic.lib"), "lib");
            }
        }
        sys
    }

    fn build_on(os: HostOs, sys: &mut FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let ok = build(os, sys, &mut out).unwrap();
        (ok, String::from_utf8(out).unwrap())
    }

    fn tool_lines(os: HostOs) -> Vec<String> {
        let mut lines: Vec<String> = required_tools(os)
            .iter()
            .map(|tool| format!("{} {}", tool.program, tool.version_arg))
            .collect();
        if os == HostOs::Windows {
            lines.extend(["make", "nasm", "pkgconf"].map(|p| line(&in_shell(p))));
        }
        lines
    }

    #[test]
    fn build_is_a_no_op_when_the_stamp_matches() {
        let mut sys = FakeSystem::default()
            .with_file(PINS_PATH, &pins_text())
            .with_file(STAMP, &stamp(&pins_text()));
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(ok);
        assert_eq!(out, "[ok] ffmpeg: up to date\n");
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn build_ignores_a_stamp_of_another_pin_file() {
        let mut sys = tools_ready(HostOs::Linux, &["nasm"]).with_file(STAMP, "old");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: missing tools"));
    }

    #[test]
    fn build_fails_without_the_pin_file() {
        let (ok, out) = build_on(HostOs::Linux, &mut FakeSystem::default());
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read xtask/ffmpeg.toml: xtask/ffmpeg.toml\n"
        );
    }

    #[test]
    fn build_fails_on_a_bad_pin_file() {
        let mut sys = FakeSystem::default().with_file(PINS_PATH, "revision = ");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: xtask/ffmpeg.toml is not valid TOML"));
    }

    #[test]
    fn build_reports_every_missing_tool_with_its_hint() {
        let mut sys = tools_ready(HostOs::Linux, &["nasm", "meson"]);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        let hint = "sudo apt install nasm meson ninja-build";
        assert!(!ok);
        assert_eq!(
            out,
            format!("[FAILED] ffmpeg: missing tools: nasm ({hint}); meson ({hint})\n")
        );
        assert!(
            !sys.commands
                .iter()
                .any(|c| c.starts_with("[remove]") || c.starts_with("curl -fsSL"))
        );
    }

    #[test]
    fn a_tool_that_exits_with_failure_is_missing() {
        let mut sys =
            tools_ready(HostOs::Linux, &["nasm"]).with_failed_capture("nasm --version", "broken");
        let (_, out) = build_on(HostOs::Linux, &mut sys);
        assert!(out.contains("missing tools: nasm"));
    }

    #[test]
    fn build_starts_from_clean_folders() {
        let pins = pins();
        let curl_ffmpeg = format!(
            "curl -fsSL --retry 3 -o {DOWNLOADS}/{} {}",
            pins.ffmpeg.file_name(),
            pins.ffmpeg.url
        );
        let mut sys = tools_ready(HostOs::Linux, &[])
            .with_file(&format!("{INSTALL}/old.txt"), "old")
            .with_run_writing(
                &curl_ffmpeg,
                &format!("{DOWNLOADS}/{}", pins.ffmpeg.file_name()),
                "ffmpeg archive",
            );
        let _ = build_on(HostOs::Linux, &mut sys);
        let position = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        let curl = position(&curl_ffmpeg);
        assert!(position("[remove] .ffmpeg/src") < curl);
        assert!(position("[remove] .ffmpeg/build") < curl);
        assert!(position("[remove] .ffmpeg/install") < curl);
    }

    #[test]
    fn build_reuses_a_download_with_the_right_hash() {
        let mut sys = complete(HostOs::Linux);
        let (ok, _) = build_on(HostOs::Linux, &mut sys);
        assert!(ok);
        assert!(!sys.commands.iter().any(|c| c.starts_with("curl -fsSL")));
    }

    #[test]
    fn build_downloads_again_when_the_hash_is_wrong() {
        let pins = pins();
        let path = format!("{DOWNLOADS}/{}", pins.dav1d.file_name());
        let curl = format!("curl -fsSL --retry 3 -o {path} {}", pins.dav1d.url);
        let mut sys = complete(HostOs::Linux)
            .with_file(&path, "corrupt")
            .with_run_writing(&curl, &path, "dav1d archive");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(
            sys.commands
                .iter()
                .filter(|c| c.starts_with("curl -fsSL"))
                .count(),
            1
        );
        assert!(sys.commands.contains(&curl));
    }

    #[test]
    fn a_second_hash_mismatch_fails_naming_both_hashes() {
        let pins = pins();
        let path = format!("{DOWNLOADS}/{}", pins.dav1d.file_name());
        let mut sys = complete(HostOs::Linux).with_file(&path, "corrupt");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!(
                "[FAILED] ffmpeg: {} has SHA-256 {}, expected {}\n",
                pins.dav1d.file_name(),
                sha256_hex(b"corrupt"),
                pins.dav1d.sha256
            )
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_download_that_leaves_no_file_fails() {
        let mut sys = tools_ready(HostOs::Linux, &[]);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.contains("has SHA-256 (unreadable), expected "));
    }

    #[test]
    fn a_failing_download_fails() {
        let pins = pins();
        let curl = format!(
            "curl -fsSL --retry 3 -o {DOWNLOADS}/{} {}",
            pins.ffmpeg.file_name(),
            pins.ffmpeg.url
        );
        let mut sys = tools_ready(HostOs::Linux, &[]).with_run(&curl, false, 0);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{curl}\x60 failed\n"));
    }

    #[test]
    fn build_runs_dav1d_then_ffmpeg_and_writes_the_stamp() {
        let pins = pins();
        let mut sys = complete(HostOs::Linux);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(out, "[ok] ffmpeg: built FFmpeg 9.1 into .ffmpeg/install\n");
        let sh = shell(HostOs::Linux, MSYS);
        let mut expected = tool_lines(HostOs::Linux);
        expected.extend(
            [
                "[remove] .ffmpeg/src",
                "[remove] .ffmpeg/build",
                "[remove] .ffmpeg/install",
                "[mkdir] .ffmpeg/downloads",
                "[mkdir] .ffmpeg/src",
                "tar -xJf .ffmpeg/downloads/ffmpeg-9.1.tar.xz -C .ffmpeg/src",
                "tar -xJf .ffmpeg/downloads/dav1d-1.5.5.tar.xz -C .ffmpeg/src",
                "tar -xzf .ffmpeg/downloads/vulkan-sdk-1.4.341.0.tar.gz -C .ffmpeg/src",
                "[env] PKG_CONFIG_PATH=/ws/.ffmpeg/install/lib/pkgconfig",
                "[mkdir] .ffmpeg/install/include",
                "[mkdir] .ffmpeg/install/lib/pkgconfig",
            ]
            .map(str::to_owned),
        );
        expected.extend(lines(&vulkan_headers_steps(&pins, "/ws")));
        expected.extend(lines(&dav1d_steps(&pins, "/ws")));
        expected.extend(lines(&ffmpeg_steps(HostOs::Linux, &pins, "/ws", 4, &sh)));
        expected.push("readelf -d /ws/.ffmpeg/install/lib/libavcodec.so".to_owned());
        expected.extend(lines(&clean_bindings_steps()));
        assert_eq!(sys.commands, expected);
        assert_eq!(
            sys.read_to_string(&format!("{INSTALL}/lib/pkgconfig/vulkan.pc"))
                .unwrap(),
            vulkan_pc("/ws/.ffmpeg/install")
        );
        assert_eq!(sys.read_to_string(STAMP).unwrap(), stamp(&pins_text()));
    }

    #[test]
    fn linux_vulkan_headers_errors_stop_the_build() {
        let mut sys = complete(HostOs::Linux).with_uncreatable(&format!("{INSTALL}/include"));
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/install/include"));

        let mut sys = complete(HostOs::Linux).with_uncreatable(&format!("{INSTALL}/lib/pkgconfig"));
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/install/lib/pkgconfig"));

        let cp = line(&vulkan_headers_steps(&pins(), "/ws")[0]);
        let mut sys = complete(HostOs::Linux).with_run(&cp, false, 0);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: `{cp}` failed\n"));

        let mut sys =
            complete(HostOs::Linux).with_unwritable(&format!("{INSTALL}/lib/pkgconfig/vulkan.pc"));
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(
            out.starts_with(
                "[FAILED] ffmpeg: cannot write .ffmpeg/install/lib/pkgconfig/vulkan.pc"
            )
        );
    }

    #[test]
    fn build_checks_the_install_names_on_macos() {
        let mut sys = complete(HostOs::MacOs);
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(ok, "{out}");
        let otool = sys.commands.len() - 2 - clean_bindings_steps().len();
        assert_eq!(
            sys.commands[otool],
            "otool -L /ws/.ffmpeg/install/lib/libavcodec.dylib"
        );
        assert_eq!(
            sys.commands[otool + 1],
            "otool -l /ws/.ffmpeg/install/lib/libavcodec.dylib"
        );
    }

    #[test]
    fn a_failing_run_path_check_fails() {
        let check = line(&run_path_check(HostOs::MacOs, "/ws").unwrap());
        let mut sys = complete(HostOs::MacOs).with_failed_capture(&check, "no such file");
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(!ok);
        assert!(
            out.starts_with(
                "[FAILED] ffmpeg: `otool -l /ws/.ffmpeg/install/lib/libavcodec.dylib` failed"
            ),
            "{out}"
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn macos_without_a_loader_path_rpath_fails_without_the_stamp() {
        let check = line(&run_path_check(HostOs::MacOs, "/ws").unwrap());
        let mut sys = complete(HostOs::MacOs).with_capture(
            &check,
            "Load command 9\n          cmd LC_RPATH\n         path /elsewhere (offset 12)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(!ok);
        assert!(out.contains("@loader_path"), "{out}");
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn macos_sets_the_dav1d_install_name_between_dav1d_and_ffmpeg() {
        let pins = pins();
        let mut sys = complete(HostOs::MacOs);
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(ok, "{out}");
        let install = "meson install -C /ws/.ffmpeg/build/dav1d";
        let rename = "install_name_tool -id @rpath/libdav1d.7.dylib /ws/.ffmpeg/install/lib/libdav1d.7.dylib";
        let sh = shell(HostOs::MacOs, "");
        let configure = line(&ffmpeg_steps(HostOs::MacOs, &pins, "/ws", 4, &sh)[0]);
        let at = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        assert_eq!(at(rename), at(install) + 1);
        assert_eq!(at(&configure), at(rename) + 1);
    }

    #[test]
    fn only_macos_sets_an_install_name() {
        for os in [HostOs::Linux, HostOs::Windows] {
            let mut sys = complete(os);
            let _ = build_on(os, &mut sys);
            assert!(
                !sys.commands
                    .iter()
                    .any(|c| c.starts_with("install_name_tool"))
            );
        }
    }

    #[test]
    fn macos_fails_when_dav1d_installed_no_versioned_dylib() {
        let mut sys = complete(HostOs::MacOs).with_unreadable(".ffmpeg/install/lib");
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot list .ffmpeg/install/lib"));
        let mut sys = with_downloads(tools_ready(HostOs::MacOs, &[]), HostOs::MacOs);
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: dav1d installed no versioned dylib in .ffmpeg/install/lib\n"
        );
    }

    #[test]
    fn macos_rejects_an_absolute_dav1d_reference() {
        let check = line(&link_check(HostOs::MacOs, "/ws").unwrap());
        let mut sys = complete(HostOs::MacOs).with_capture(
            &check,
            "libavcodec.dylib:\n\t@rpath/libavcodec.61.dylib (compatibility version 61.0.0)\n\t/ws/.ffmpeg/install/lib/libdav1d.7.dylib (compatibility version 7.0.0)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, &mut sys);
        assert!(!ok);
        assert!(out.contains("/ws/.ffmpeg/install/lib/libdav1d.7.dylib"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_real_build_cleans_the_cached_bindings_last() {
        let mut sys = complete(HostOs::Linux);
        let (ok, _) = build_on(HostOs::Linux, &mut sys);
        assert!(ok);
        let n = sys.commands.len();
        assert_eq!(sys.commands[n - 2], "cargo clean -p ffmpeg-sys-next");
        assert_eq!(
            sys.commands[n - 1],
            "cargo clean -p ffmpeg-sys-next --target-dir target/llvm-cov-target"
        );
    }

    #[test]
    fn a_failing_bindings_clean_does_not_fail_the_build() {
        let mut sys = complete(HostOs::Linux).with_failed_capture(
            "cargo clean -p ffmpeg-sys-next",
            "error: package ID specification `ffmpeg-sys-next` did not match any packages",
        );
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(sys.read_to_string(STAMP).unwrap(), stamp(&pins_text()));
    }

    #[test]
    fn a_failed_build_does_not_clean_the_bindings() {
        let bad = format!("{}#define CONFIG_GPL 1\n", config_h(HostOs::Linux));
        let mut sys =
            complete(HostOs::Linux).with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &bad);
        let _ = build_on(HostOs::Linux, &mut sys);
        assert!(!sys.commands.iter().any(|c| c.starts_with("cargo clean")));
    }

    #[test]
    fn a_workspace_path_with_whitespace_is_refused_before_anything_runs() {
        for root in ["/home/a b/koma", "/home/a\tb/koma", r"C:\Users\A B\koma"] {
            let mut sys = tools_ready(HostOs::Linux, &[]).with_root(root);
            let (ok, out) = build_on(HostOs::Linux, &mut sys);
            assert!(!ok, "{root}");
            assert_eq!(
                out,
                format!(
                    "[FAILED] ffmpeg: the workspace path {root} contains whitespace; FFmpeg's configure splits pkg-config flags at spaces, so clone Koma to a path without whitespace\n"
                ),
            );
            assert!(sys.commands.is_empty(), "{root}");
        }
    }

    #[test]
    fn windows_build_uses_msys2_and_builds_zlib_first() {
        let pins = pins();
        let mut sys = complete(HostOs::Windows);
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(ok, "{out}");
        let sh = shell(HostOs::Windows, MSYS);
        let tar = format!(r"{MSYS}\usr\bin\tar.exe -xJf");
        let mut expected = tool_lines(HostOs::Windows);
        expected.extend([
            "[remove] .ffmpeg/src".to_owned(),
            "[remove] .ffmpeg/build".to_owned(),
            "[remove] .ffmpeg/install".to_owned(),
            "[mkdir] .ffmpeg/downloads".to_owned(),
            "[mkdir] .ffmpeg/src".to_owned(),
            format!("{tar} .ffmpeg/downloads/ffmpeg-9.1.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/dav1d-1.5.5.tar.xz -C .ffmpeg/src"),
            format!(
                "{tar} .ffmpeg/downloads/{} -C .ffmpeg/src",
                pins.zlib.file_name()
            ),
            "[env] MSYSTEM=MSYS".to_owned(),
            "[env] MSYS2_PATH_TYPE=inherit".to_owned(),
            "[env] CHERE_INVOKING=1".to_owned(),
        ]);
        expected.extend(lines(&zlib_steps(&pins, r"C:\ws")));
        expected
            .push("[copy] .ffmpeg/install/lib/zlibstatic.lib .ffmpeg/install/lib/z.lib".to_owned());
        expected.push("[env] PKG_CONFIG_PATH=/c/ws/.ffmpeg/install/lib/pkgconfig".to_owned());
        expected.extend(lines(&dav1d_steps(&pins, r"C:\ws")));
        expected.extend(lines(&ffmpeg_steps(
            HostOs::Windows,
            &pins,
            r"C:\ws",
            4,
            &sh,
        )));
        expected.extend(lines(&clean_bindings_steps()));
        assert_eq!(sys.commands, expected);
        assert_eq!(sys.read_to_string(STAMP).unwrap(), stamp(&pins_text()));
    }

    #[test]
    fn windows_build_honours_komamsys2() {
        let mut sys = complete(HostOs::Windows).with_env("KOMA_MSYS2", r"D:\msys");
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert!(out.contains(r"D:\msys\usr\bin\bash.exe"));
    }

    #[test]
    fn windows_build_needs_the_msys2_shell() {
        let mut sys = FakeSystem::default()
            .with_windows_root()
            .with_file(PINS_PATH, &pins_text());
        for tool in required_tools(HostOs::Windows) {
            sys = sys.with_capture(&format!("{} {}", tool.program, tool.version_arg), "");
        }
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!(
                "[FAILED] ffmpeg: missing tools: MSYS2 bash at {MSYS}\\usr\\bin\\bash.exe (install MSYS2 or set KOMA_MSYS2)\n"
            )
        );
    }

    #[test]
    fn windows_build_needs_make_nasm_and_pkgconf_in_msys2() {
        let mut sys = tools_ready(HostOs::Windows, &["make", "nasm", "pkgconf"]);
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: missing tools: make (in MSYS2: pacman -S make); nasm (in MSYS2: pacman -S nasm); pkgconf (in MSYS2: pacman -S pkgconf)\n"
        );
    }

    #[test]
    fn windows_refuses_msys2_link_exe() {
        let link = format!(r"{MSYS}\usr\bin\link.exe");
        let mut sys = tools_ready(HostOs::Windows, &[]).with_file(&link, "");
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!("[FAILED] ffmpeg: missing tools: {link} hides MSVC's link.exe (rename it)\n")
        );
        assert!(!sys.commands.iter().any(|c| c.starts_with("[remove]")));
    }

    #[test]
    fn windows_build_fails_without_a_zlib_static_library() {
        let mut sys = with_downloads(tools_ready(HostOs::Windows, &[]), HostOs::Windows);
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: zlib installed no static library in .ffmpeg/install/lib\n"
        );
    }

    #[test]
    fn a_failing_step_fails_naming_the_command() {
        let pins = pins();
        let setup = line(&dav1d_steps(&pins, "/ws")[0]);
        let mut sys = complete(HostOs::Linux).with_run(&setup, false, 0);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{setup}\x60 failed\n"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_failing_unpack_fails() {
        let tar = "tar -xJf .ffmpeg/downloads/ffmpeg-9.1.tar.xz -C .ffmpeg/src";
        let mut sys = complete(HostOs::Linux).with_run(tar, false, 0);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{tar}\x60 failed\n"));
    }

    #[test]
    fn a_failing_zlib_step_fails() {
        let configure = line(&zlib_steps(&pins(), r"C:\ws")[0]);
        let mut sys = complete(HostOs::Windows).with_run(&configure, false, 0);
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!("[FAILED] ffmpeg: \x60{configure}\x60 failed\n")
        );
    }

    #[test]
    fn a_failing_ffmpeg_step_fails() {
        let sh = shell(HostOs::Linux, MSYS);
        let make = line(&ffmpeg_steps(HostOs::Linux, &pins(), "/ws", 4, &sh)[1]);
        let mut sys = complete(HostOs::Linux).with_run(&make, false, 0);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{make}\x60 failed\n"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_bad_config_h_fails_without_writing_the_stamp() {
        let bad = format!("{}#define CONFIG_GPL 1\n", config_h(HostOs::Linux));
        let mut sys =
            complete(HostOs::Linux).with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &bad);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: config.h enables GPL (CONFIG_GPL is 1)\n"
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn several_config_problems_are_joined() {
        let mut sys = complete(HostOs::Linux).with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), "");
        let (_, out) = build_on(HostOs::Linux, &mut sys);
        assert!(out.contains("dav1d support (CONFIG_LIBDAV1D is not 1); config.h lacks zlib"));
    }

    #[test]
    fn a_missing_config_h_fails() {
        let mut sys = with_downloads(tools_ready(HostOs::Linux, &[]), HostOs::Linux);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read .ffmpeg/src/ffmpeg-9.1/config.h: .ffmpeg/src/ffmpeg-9.1/config.h\n"
        );
    }

    #[test]
    fn a_missing_config_components_h_fails() {
        let mut sys = with_downloads(tools_ready(HostOs::Linux, &[]), HostOs::Linux).with_file(
            &format!("{SRC}/ffmpeg-9.1/config.h"),
            &config_h(HostOs::Linux),
        );
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read .ffmpeg/src/ffmpeg-9.1/config_components.h: .ffmpeg/src/ffmpeg-9.1/config_components.h\n"
        );
    }

    #[test]
    fn a_missing_opus_decoder_fails() {
        let mut sys = complete(HostOs::Linux).with_file(
            &format!("{SRC}/ffmpeg-9.1/config_components.h"),
            "#define CONFIG_OPUS_DECODER 0\n",
        );
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.contains("the Opus decoder (CONFIG_OPUS_DECODER is not 1)"));
    }

    #[test]
    fn a_missing_runpath_fails_without_writing_the_stamp() {
        let check = line(&link_check(HostOs::Linux, "/ws").unwrap());
        let mut sys =
            complete(HostOs::Linux).with_capture(&check, " 0x0001 (NEEDED) libdav1d.so\n");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: libavcodec.so has no RUNPATH of $ORIGIN\n"
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_failing_link_check_fails() {
        let check = line(&link_check(HostOs::Linux, "/ws").unwrap());
        let mut sys = complete(HostOs::Linux).with_failed_capture(&check, "no such file");
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with(
            "[FAILED] ffmpeg: \x60readelf -d /ws/.ffmpeg/install/lib/libavcodec.so\x60 failed"
        ));
    }

    #[test]
    fn an_unwritable_stamp_fails() {
        let mut sys = complete(HostOs::Linux).with_unwritable(STAMP);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot write .ffmpeg/install/koma-ffmpeg.stamp"));
    }

    #[test]
    fn an_undeletable_folder_fails() {
        let mut sys = tools_ready(HostOs::Linux, &[]).with_unwritable(SRC);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot remove .ffmpeg/src"));
    }

    #[test]
    fn an_uncreatable_source_folder_fails() {
        let mut sys =
            with_downloads(tools_ready(HostOs::Linux, &[]), HostOs::Linux).with_uncreatable(SRC);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/src"));
    }

    #[test]
    fn windows_build_fails_when_the_library_folder_cannot_be_listed() {
        let mut sys = complete(HostOs::Windows).with_unreadable(".ffmpeg/install/lib");
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot list .ffmpeg/install/lib"));
    }

    #[test]
    fn windows_build_fails_when_z_lib_cannot_be_written() {
        let mut sys = complete(HostOs::Windows).with_unwritable(".ffmpeg/install/lib/z.lib");
        let (ok, out) = build_on(HostOs::Windows, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot copy zlibstatic.lib to z.lib"));
    }

    #[test]
    fn an_uncreatable_folder_fails() {
        let mut sys = tools_ready(HostOs::Linux, &[]).with_uncreatable(DOWNLOADS);
        let (ok, out) = build_on(HostOs::Linux, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/downloads"));
    }
}
