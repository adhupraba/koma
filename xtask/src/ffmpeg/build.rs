//! `cargo xtask ffmpeg build`: builds FFmpeg 9.1 and the pinned libass stack from the pinned sources into
//! `.ffmpeg/install` (specs: 2026-12-09-koma-ffmpeg-step3-design.md, 2026-12-20-koma-subs-step6-design.md).
//!
//! The decisions (commands, checks) live in [`super::recipe`]; this module only runs them in order.

use super::pins::{Archive, PINS_PATH, Pins, parse_pins, stamp};
use super::recipe::{
    BUILD, DOWNLOADS, INSTALL, SRC, STAMP, Step, WINDOWS_MSYS_PROGRAMS, clean_bindings_steps,
    component_problems, config_problems, dav1d_cc, dav1d_steps, dylib_name, ffmpeg_steps,
    freetype_steps, fribidi_steps, harfbuzz_steps, in_dir, install_name_step, libass_bin_problems,
    libass_config_problems, libass_link_check, libass_link_problem, libass_steps, link_check,
    link_problem, msys_path, required_tools, run_path_check, run_path_problem, shell,
    vulkan_headers_steps, vulkan_pc, windows_pkgconf_hint, windows_pkgconf_path, zlib_static_name,
    zlib_steps,
};
use crate::system::{System, remove_dir_if_present, run_checked, stdout_of};
use crate::tools::{HostArch, HostOs, sha256_hex};
use anyhow::{Context, bail};
use std::io::Write;

/// Where MSYS2 is installed unless `KOMA_MSYS2` says otherwise.
const DEFAULT_MSYS2_ROOT: &str = r"C:\msys64";

/// Builds FFmpeg for `os` and `arch` unless the installed build is current; prints `[ok]` or `[FAILED]` and
/// returns whether it worked.
///
/// # Errors
/// Never fails: every problem is reported as a `[FAILED]` line and `false`. The `Result` keeps the signature of
/// the other commands.
#[allow(clippy::unnecessary_wraps)] // same signature as the other commands, which can fail with an error
pub fn build(
    os: HostOs,
    arch: HostArch,
    sys: &mut dyn System,
    out: &mut dyn Write,
) -> anyhow::Result<bool> {
    match try_build(os, arch, sys) {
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

fn try_build(os: HostOs, arch: HostArch, sys: &mut dyn System) -> anyhow::Result<String> {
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
    verify_patches(&pins, sys)?;
    let msys2_root = sys
        .env_var("KOMA_MSYS2")
        .unwrap_or_else(|| DEFAULT_MSYS2_ROOT.to_owned());
    let sh = shell(os, &msys2_root);
    check_tools(os, arch, sys, &root, &msys2_root)?;

    for folder in [SRC, BUILD, INSTALL] {
        remove_dir_if_present(sys, folder).with_context(|| format!("cannot remove {folder}"))?;
    }
    sys.create_dir_all(DOWNLOADS)
        .with_context(|| format!("cannot create {DOWNLOADS}"))?;
    let archives = archives_for(os, &pins);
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
    if os == HostOs::Windows {
        // Meson on Windows uses the native pkgconf for its architecture because MSYS's msys-2.0 pkgconf
        // splits PKG_CONFIG_PATH on ':' and cannot read Windows `.pc` paths; FFmpeg's MSYS shell keeps its own
        // pkgconf and PKG_CONFIG_PATH. V-105 (confirmed 2026-12-21, PR #74 run 50774081272): x64
        // `ucrt64` pkgconf. V-132 (confirmed 2026-12-31, CI run 52979423655): arm64 `clangarm64`
        // pkgconf.
        sys.set_child_env("PKG_CONFIG", &windows_pkgconf_path(arch, &msys2_root));
    }
    let jobs = sys.parallelism();
    let libass_dylib = if os == HostOs::Linux {
        install_vulkan_headers(sys, &pins, &root)?;
        run_dav1d_steps(sys, os, arch, &pins, &root)?;
        run_steps(sys, &libass_steps(os, &pins, &root, jobs, &sh))?;
        String::new()
    } else if os == HostOs::Windows {
        run_steps(sys, &freetype_steps(&pins, &root))?;
        run_steps(sys, &harfbuzz_steps(&pins, &root))?;
        run_steps(sys, &fribidi_steps(&pins, &root))?;
        run_steps(sys, &libass_steps(os, &pins, &root, jobs, &sh))?;
        run_dav1d_steps(sys, os, arch, &pins, &root)?;
        String::new()
    } else {
        run_steps(sys, &freetype_steps(&pins, &root))?;
        fix_install_name(sys, &root, "libfreetype.", "FreeType")?;
        run_steps(sys, &harfbuzz_steps(&pins, &root))?;
        fix_install_name(sys, &root, "libharfbuzz.", "HarfBuzz")?;
        run_steps(sys, &fribidi_steps(&pins, &root))?;
        fix_install_name(sys, &root, "libfribidi.", "FriBidi")?;
        run_steps(sys, &libass_steps(os, &pins, &root, jobs, &sh))?;
        let name = fix_install_name(sys, &root, "libass.", "libass")?;
        run_dav1d_steps(sys, os, arch, &pins, &root)?;
        fix_install_name(sys, &root, "libdav1d.", "dav1d")?;
        name
    };
    run_steps(sys, &ffmpeg_steps(os, arch, &pins, &root, jobs, &sh))?;

    verify(os, &pins, sys, &root, &libass_dylib)?;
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
    Ok(format!(
        "built FFmpeg {version} and the libass stack into {INSTALL}"
    ))
}

/// The archives `os` fetches and extracts.
fn archives_for(os: HostOs, pins: &Pins) -> Vec<&Archive> {
    let mut archives = vec![&pins.ffmpeg, &pins.dav1d];
    match os {
        HostOs::Linux => {
            archives.push(&pins.vulkan_headers);
            archives.push(&pins.libass);
        }
        HostOs::MacOs => {
            archives.push(&pins.libass);
            archives.push(&pins.freetype);
            archives.push(&pins.harfbuzz);
            archives.push(&pins.fribidi);
        }
        HostOs::Windows => {
            archives.push(&pins.zlib);
            archives.push(&pins.libass);
            archives.push(&pins.freetype);
            archives.push(&pins.harfbuzz);
            archives.push(&pins.fribidi);
        }
    }
    archives
}

/// Makes sure every carried patch file matches its pinned SHA-256 before anything is downloaded, removed or
/// built.
fn verify_patches(pins: &Pins, sys: &dyn System) -> anyhow::Result<()> {
    for patch in &pins.libass_patches {
        let path = patch.path();
        let bytes = sys
            .read_bytes(&path)
            .with_context(|| format!("cannot read patch file {path}"))?;
        let actual = sha256_hex(&bytes);
        if actual != patch.sha256 {
            bail!("{path} has SHA-256 {actual}, expected {}", patch.sha256);
        }
    }
    Ok(())
}

/// The name of the versioned dylib `library` installed with `prefix` under `.ffmpeg/install/lib`.
fn versioned_dylib(sys: &dyn System, prefix: &str, library: &str) -> anyhow::Result<String> {
    let lib = format!("{INSTALL}/lib");
    let listing = sys
        .list_dir(&lib)
        .with_context(|| format!("cannot list {lib}"))?;
    let Some(name) = dylib_name(prefix, &listing) else {
        bail!("{library} installed no versioned dylib in {lib}");
    };
    Ok(name)
}

/// Gives the installed `library` dylib an `@rpath` install name before the next library or FFmpeg links it, and
/// returns the versioned dylib name it fixed.
fn fix_install_name(
    sys: &mut dyn System,
    root: &str,
    prefix: &str,
    library: &str,
) -> anyhow::Result<String> {
    let name = versioned_dylib(sys, prefix, library)?;
    run_steps(sys, &[install_name_step(root, &name)])?;
    Ok(name)
}

/// Whether `program args` starts and exits successfully.
fn answers(sys: &mut dyn System, program: &str, args: &[String]) -> bool {
    sys.capture(program, args)
        .is_ok_and(|captured| captured.success)
}

/// Fails with one line naming every missing tool and how to install it.
fn check_tools(
    os: HostOs,
    arch: HostArch,
    sys: &mut dyn System,
    root: &str,
    msys2_root: &str,
) -> anyhow::Result<()> {
    let mut missing = Vec::new();
    for tool in required_tools(os, arch) {
        if !answers(sys, tool.program, &[tool.version_arg.to_owned()]) {
            missing.push(format!("{} ({})", tool.program, tool.hint));
        }
    }
    if os == HostOs::Windows {
        let sh = shell(os, msys2_root);
        if sys.exists(&sh.program) {
            for program in WINDOWS_MSYS_PROGRAMS {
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
        let native_pkgconf = windows_pkgconf_path(arch, msys2_root);
        if !answers(sys, &native_pkgconf, &["--version".to_owned()]) {
            missing.push(format!("{native_pkgconf} ({})", windows_pkgconf_hint(arch)));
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

/// Runs dav1d's steps, selecting its C compiler via `CC` when `dav1d_cc` asks for one and restoring `CC=cl`
/// afterwards, even when a step fails.
fn run_dav1d_steps(
    sys: &mut dyn System,
    os: HostOs,
    arch: HostArch,
    pins: &Pins,
    root: &str,
) -> anyhow::Result<()> {
    let steps = dav1d_steps(pins, root);
    let Some(cc) = dav1d_cc(os, arch) else {
        return run_steps(sys, &steps);
    };
    sys.set_child_env("CC", cc);
    let result = run_steps(sys, &steps);
    sys.set_child_env("CC", "cl");
    result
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

/// Checks the configurations and, where there is one, how each built library finds its dependencies.
fn verify(
    os: HostOs,
    pins: &Pins,
    sys: &mut dyn System,
    root: &str,
    libass_dylib: &str,
) -> anyhow::Result<()> {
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
    let libass_config_path = match os {
        HostOs::Windows => format!("{BUILD}/libass/config.h"),
        HostOs::Linux | HostOs::MacOs => format!("{SRC}/{}/config.h", pins.libass.folder()),
    };
    let libass_config = sys
        .read_to_string(&libass_config_path)
        .with_context(|| format!("cannot read {libass_config_path}"))?;
    problems.extend(libass_config_problems(os, &libass_config));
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
    if let Some(check) = run_path_check(os, root, "libavcodec.dylib") {
        let args: Vec<&str> = check.args.iter().map(String::as_str).collect();
        let output = stdout_of(sys, &check.program, &args)?;
        if let Some(problem) = run_path_problem(os, &output, "libavcodec.dylib") {
            bail!("{problem}");
        }
    }
    if let Some(check) = libass_link_check(os, root, libass_dylib) {
        let args: Vec<&str> = check.args.iter().map(String::as_str).collect();
        let output = stdout_of(sys, &check.program, &args)?;
        let library = if os == HostOs::MacOs {
            "libass.dylib"
        } else {
            "libass.so"
        };
        let prefix = sys.absolute(INSTALL);
        if let Some(problem) = libass_link_problem(os, &output, library, &prefix) {
            bail!("{problem}");
        }
    }
    if let Some(check) = run_path_check(os, root, "libass.dylib") {
        let args: Vec<&str> = check.args.iter().map(String::as_str).collect();
        let output = stdout_of(sys, &check.program, &args)?;
        if let Some(problem) = run_path_problem(os, &output, "libass.dylib") {
            bail!("{problem}");
        }
    }
    if os == HostOs::Windows {
        let bin = format!("{INSTALL}/bin");
        let listing = sys
            .list_dir(&bin)
            .with_context(|| format!("cannot list {bin}"))?;
        let problems = libass_bin_problems(os, &listing);
        if !problems.is_empty() {
            bail!("{}", problems.join("; "));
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
        Shell, Step, clean_bindings_steps, dav1d_steps, ffmpeg_steps, freetype_steps,
        fribidi_steps, harfbuzz_steps, install_name_step, libass_link_check, libass_steps,
        link_check, required_tools, run_path_check, shell, zlib_steps,
    };
    use crate::tools::sha256_hex;

    const REAL_PINS: &str = include_str!("../../ffmpeg.toml");
    const MSYS: &str = r"C:\msys64";
    const GOOD_RUNPATH: &str = " 0x000000000000001d (RUNPATH)  Library runpath: [$ORIGIN]\n";
    const OTOOL_RUN_PATH: &str = "Load command 9\n          cmd LC_RPATH\n      cmdsize 32\n         path @loader_path (offset 12)\n";

    fn fake_patch(name: &str) -> String {
        format!("fake patch {name}")
    }

    fn pins_text() -> String {
        let real = parse_pins(REAL_PINS).unwrap();
        let mut text = REAL_PINS
            .replace(&real.ffmpeg.sha256, &sha256_hex(b"ffmpeg archive"))
            .replace(&real.dav1d.sha256, &sha256_hex(b"dav1d archive"))
            .replace(&real.zlib.sha256, &sha256_hex(b"zlib archive"))
            .replace(
                &real.vulkan_headers.sha256,
                &sha256_hex(b"vulkan headers archive"),
            )
            .replace(&real.freetype.sha256, &sha256_hex(b"freetype archive"))
            .replace(&real.harfbuzz.sha256, &sha256_hex(b"harfbuzz archive"))
            .replace(&real.fribidi.sha256, &sha256_hex(b"fribidi archive"))
            .replace(&real.libass.sha256, &sha256_hex(b"libass archive"));
        for patch in &real.libass_patches {
            let hash = sha256_hex(fake_patch(&patch.name).as_bytes());
            // Each hash belongs to one entry.
            text = text.replacen(&patch.sha256, &hash, 1);
        }
        text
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

    fn in_shell_at(msys2: &str, program: &str) -> Step {
        let sh = shell(HostOs::Windows, msys2);
        crate::ffmpeg::recipe::in_dir(&sh, "/c/ws", &[program.to_owned(), "--version".to_owned()])
    }

    fn add_fake_patches(mut sys: FakeSystem) -> FakeSystem {
        for patch in pins().libass_patches {
            sys = sys.with_file(&patch.path(), &fake_patch(&patch.name));
        }
        sys
    }

    /// A system where every tool answers, except those in "skip"; no downloads, no build products.
    fn tools_ready_at(os: HostOs, arch: HostArch, skip: &[&str], msys2: &str) -> FakeSystem {
        let mut sys = add_fake_patches(FakeSystem::default().with_file(PINS_PATH, &pins_text()));
        if os == HostOs::Windows {
            sys = sys
                .with_windows_root()
                .with_file(&format!(r"{msys2}\usr\bin\bash.exe"), "");
            for program in WINDOWS_MSYS_PROGRAMS {
                if !skip.contains(&program) {
                    sys = sys.with_capture(&line(&in_shell_at(msys2, program)), "");
                }
            }
            let key = match arch {
                HostArch::X64 => "ucrt64-pkgconf",
                HostArch::Arm64 => "clangarm64-pkgconf",
            };
            if !skip.contains(&key) {
                let native = windows_pkgconf_path(arch, msys2);
                sys = sys.with_capture(&format!("{native} --version"), "");
            }
        }
        for tool in required_tools(os, arch) {
            if !skip.contains(&tool.program) {
                sys = sys.with_capture(&format!("{} {}", tool.program, tool.version_arg), "");
            }
        }
        sys
    }

    fn tools_ready(os: HostOs, arch: HostArch, skip: &[&str]) -> FakeSystem {
        tools_ready_at(os, arch, skip, MSYS)
    }

    fn archive_list(os: HostOs, pins: &Pins) -> Vec<(&'static str, &Archive, &'static str)> {
        let ffmpeg = ("ffmpeg", &pins.ffmpeg, "ffmpeg archive");
        let dav1d = ("dav1d", &pins.dav1d, "dav1d archive");
        let libass = ("libass", &pins.libass, "libass archive");
        let freetype = ("freetype", &pins.freetype, "freetype archive");
        let harfbuzz = ("harfbuzz", &pins.harfbuzz, "harfbuzz archive");
        let fribidi = ("fribidi", &pins.fribidi, "fribidi archive");
        match os {
            HostOs::Linux => vec![
                ffmpeg,
                dav1d,
                (
                    "vulkan_headers",
                    &pins.vulkan_headers,
                    "vulkan headers archive",
                ),
                libass,
            ],
            HostOs::MacOs => vec![ffmpeg, dav1d, libass, freetype, harfbuzz, fribidi],
            HostOs::Windows => vec![
                ffmpeg,
                dav1d,
                ("zlib", &pins.zlib, "zlib archive"),
                libass,
                freetype,
                harfbuzz,
                fribidi,
            ],
        }
    }

    fn with_downloads(mut sys: FakeSystem, os: HostOs) -> FakeSystem {
        let pins = pins();
        for (_, archive, contents) in archive_list(os, &pins) {
            sys = sys.with_file(&format!("{DOWNLOADS}/{}", archive.file_name()), contents);
        }
        sys
    }

    /// Everything a successful build needs, with empty downloads that curl fetches on demand.
    fn fresh_downloads(os: HostOs, arch: HostArch, msys2: &str) -> FakeSystem {
        let pins = pins();
        let mut sys = tools_ready_at(os, arch, &[], msys2);
        for (_, archive, contents) in archive_list(os, &pins) {
            let path = format!("{DOWNLOADS}/{}", archive.file_name());
            let curl = format!("curl -fsSL --retry 3 -o {path} {}", archive.url);
            sys = sys.with_run_writing(&curl, &path, contents);
        }
        // Add the post-build files without the preloaded downloads.
        let complete = complete_at(os, arch, msys2);
        let required = [
            format!("{SRC}/ffmpeg-9.1/config.h"),
            format!("{SRC}/ffmpeg-9.1/config_components.h"),
            format!("{SRC}/libass-0.17.5/config.h"),
            format!("{BUILD}/libass/config.h"),
            format!("{INSTALL}/lib/zlibstatic.lib"),
            format!("{INSTALL}/bin/ass-9.dll"),
            format!("{INSTALL}/bin/fribidi-0.dll"),
            format!("{INSTALL}/lib/libdav1d.dylib"),
            format!("{INSTALL}/lib/libdav1d.7.dylib"),
            format!("{INSTALL}/lib/libfreetype.6.dylib"),
            format!("{INSTALL}/lib/libharfbuzz.0.dylib"),
            format!("{INSTALL}/lib/libfribidi.0.dylib"),
            format!("{INSTALL}/lib/libass.9.dylib"),
        ];
        for path in required {
            if let Ok(contents) = complete.read_to_string(&path) {
                sys = sys.with_file(&path, &contents);
            }
        }
        match os {
            HostOs::Linux => {
                let check = line(&link_check(os, "/ws").unwrap());
                let libass_check = line(&libass_link_check(os, "/ws", "").unwrap());
                sys = sys.with_capture(&check, GOOD_RUNPATH).with_capture(
                    &libass_check,
                    " 0x0000000000000001 (NEEDED) Shared library: [libfribidi.so.0]\n",
                );
            }
            HostOs::MacOs => {
                let check = line(&link_check(os, "/ws").unwrap());
                let run_path = line(&run_path_check(os, "/ws", "libavcodec.dylib").unwrap());
                let libass_check = line(&libass_link_check(os, "/ws", "libass.9.dylib").unwrap());
                let libass_run_path = line(&run_path_check(os, "/ws", "libass.dylib").unwrap());
                sys = sys
                    .with_capture(&run_path, OTOOL_RUN_PATH)
                    .with_capture(&libass_run_path, OTOOL_RUN_PATH)
                    .with_capture(
                        &check,
                        "libavcodec.dylib:\n\t@rpath/libavcodec.61.dylib (compatibility version 61.0.0)\n\t@rpath/libdav1d.7.dylib (compatibility version 7.0.0)\n",
                    )
                    .with_capture(
                        &libass_check,
                        "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n\t@rpath/libfribidi.0.dylib (compatibility version 0.0.0)\n",
                    );
            }
            HostOs::Windows => {}
        }
        sys
    }

    fn libass_config_h(os: HostOs) -> String {
        use std::fmt::Write as _;
        let provider = match os {
            HostOs::Linux => "CONFIG_FONTCONFIG",
            HostOs::MacOs => "CONFIG_CORETEXT",
            HostOs::Windows => "CONFIG_DIRECTWRITE",
        };
        let mut text = format!("#define {provider} 1\n#define CONFIG_ASM 1\n");
        for (define, owner) in [
            ("CONFIG_FONTCONFIG", HostOs::Linux),
            ("CONFIG_CORETEXT", HostOs::MacOs),
            ("CONFIG_DIRECTWRITE", HostOs::Windows),
        ] {
            if owner != os {
                let _ = writeln!(text, "#define {define} 0");
            }
        }
        text
    }

    /// Everything a successful build needs, with the downloads in place.
    fn complete_at(os: HostOs, arch: HostArch, msys2: &str) -> FakeSystem {
        let mut sys = with_downloads(tools_ready_at(os, arch, &[], msys2), os)
            .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &config_h(os))
            .with_file(
                &format!("{SRC}/ffmpeg-9.1/config_components.h"),
                &config_components_h(os),
            );
        let libass_config_path = if os == HostOs::Windows {
            format!("{BUILD}/libass/config.h")
        } else {
            format!("{SRC}/libass-0.17.5/config.h")
        };
        sys = sys.with_file(&libass_config_path, &libass_config_h(os));
        match os {
            HostOs::Linux => {
                let check = link_check(os, "/ws").unwrap();
                let libass_check = libass_link_check(os, "/ws", "").unwrap();
                sys = sys.with_capture(&line(&check), GOOD_RUNPATH).with_capture(
                    &line(&libass_check),
                    " 0x0000000000000001 (NEEDED) Shared library: [libfribidi.so.0]\n",
                );
            }
            HostOs::MacOs => {
                let check = link_check(os, "/ws").unwrap();
                let run_path = run_path_check(os, "/ws", "libavcodec.dylib").unwrap();
                let libass_check = libass_link_check(os, "/ws", "libass.9.dylib").unwrap();
                let libass_run_path = run_path_check(os, "/ws", "libass.dylib").unwrap();
                sys = sys
                    .with_capture(&line(&run_path), OTOOL_RUN_PATH)
                    .with_capture(&line(&libass_run_path), OTOOL_RUN_PATH)
                    .with_capture(
                        &line(&check),
                        "libavcodec.dylib:\n\t@rpath/libavcodec.61.dylib (compatibility version 61.0.0)\n\t@rpath/libdav1d.7.dylib (compatibility version 7.0.0)\n",
                    )
                    .with_capture(
                        &line(&libass_check),
                        "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n\t@rpath/libfribidi.0.dylib (compatibility version 0.0.0)\n",
                    )
                    .with_file(&format!("{INSTALL}/lib/libdav1d.dylib"), "link")
                    .with_file(&format!("{INSTALL}/lib/libdav1d.7.dylib"), "dylib")
                    .with_file(&format!("{INSTALL}/lib/libfreetype.6.dylib"), "dylib")
                    .with_file(&format!("{INSTALL}/lib/libharfbuzz.0.dylib"), "dylib")
                    .with_file(&format!("{INSTALL}/lib/libfribidi.0.dylib"), "dylib")
                    .with_file(&format!("{INSTALL}/lib/libass.9.dylib"), "dylib");
            }
            HostOs::Windows => {
                sys = sys
                    .with_file(&format!("{INSTALL}/lib/zlibstatic.lib"), "lib")
                    .with_file(&format!("{INSTALL}/bin/ass-9.dll"), "dll")
                    .with_file(&format!("{INSTALL}/bin/fribidi-0.dll"), "dll");
            }
        }
        sys
    }

    fn complete(os: HostOs, arch: HostArch) -> FakeSystem {
        complete_at(os, arch, MSYS)
    }

    fn build_on(os: HostOs, arch: HostArch, sys: &mut FakeSystem) -> (bool, String) {
        let mut out = Vec::new();
        let ok = build(os, arch, sys, &mut out).unwrap();
        (ok, String::from_utf8(out).unwrap())
    }

    fn tool_lines_at(os: HostOs, arch: HostArch, msys2: &str) -> Vec<String> {
        let mut lines: Vec<String> = required_tools(os, arch)
            .iter()
            .map(|tool| format!("{} {}", tool.program, tool.version_arg))
            .collect();
        if os == HostOs::Windows {
            lines.extend(WINDOWS_MSYS_PROGRAMS.map(|p| line(&in_shell_at(msys2, p))));
            lines.push(format!("{} --version", windows_pkgconf_path(arch, msys2)));
        }
        lines
    }

    fn tool_lines(os: HostOs, arch: HostArch) -> Vec<String> {
        tool_lines_at(os, arch, MSYS)
    }

    #[test]
    fn build_is_a_no_op_when_the_stamp_matches() {
        let mut sys = FakeSystem::default()
            .with_file(PINS_PATH, &pins_text())
            .with_file(STAMP, &stamp(&pins_text()));
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok);
        assert_eq!(out, "[ok] ffmpeg: up to date\n");
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn build_ignores_a_stamp_of_another_pin_file() {
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &["nasm"]).with_file(STAMP, "old");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: missing tools"));
    }

    #[test]
    fn build_fails_without_the_pin_file() {
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut FakeSystem::default());
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read xtask/ffmpeg.toml: xtask/ffmpeg.toml\n"
        );
    }

    #[test]
    fn build_fails_on_a_bad_pin_file() {
        let mut sys = FakeSystem::default().with_file(PINS_PATH, "revision = ");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: xtask/ffmpeg.toml is not valid TOML"));
    }

    #[test]
    fn build_reports_every_missing_tool_with_its_hint() {
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &["nasm", "meson"]);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        let hint = "sudo apt install nasm meson ninja-build patch";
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
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &["nasm"])
            .with_failed_capture("nasm --version", "broken");
        let (_, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[])
            .with_file(&format!("{INSTALL}/old.txt"), "old")
            .with_run_writing(
                &curl_ffmpeg,
                &format!("{DOWNLOADS}/{}", pins.ffmpeg.file_name()),
                "ffmpeg archive",
            );
        let _ = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        let position = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        let curl = position(&curl_ffmpeg);
        assert!(position("[remove] .ffmpeg/src") < curl);
        assert!(position("[remove] .ffmpeg/build") < curl);
        assert!(position("[remove] .ffmpeg/install") < curl);
    }

    #[test]
    fn build_reuses_a_download_with_the_right_hash() {
        let mut sys = complete(HostOs::Linux, HostArch::X64);
        let (ok, _) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok);
        assert!(!sys.commands.iter().any(|c| c.starts_with("curl -fsSL")));
    }

    #[test]
    fn build_downloads_again_when_the_hash_is_wrong() {
        let pins = pins();
        let path = format!("{DOWNLOADS}/{}", pins.dav1d.file_name());
        let curl = format!("curl -fsSL --retry 3 -o {path} {}", pins.dav1d.url);
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_file(&path, "corrupt")
            .with_run_writing(&curl, &path, "dav1d archive");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_file(&path, "corrupt");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[]);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[]).with_run(&curl, false, 0);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{curl}\x60 failed\n"));
    }

    #[test]
    fn build_runs_dav1d_then_ffmpeg_and_writes_the_stamp() {
        let pins = pins();
        let mut sys = complete(HostOs::Linux, HostArch::X64);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(
            out,
            "[ok] ffmpeg: built FFmpeg 9.1 and the libass stack into .ffmpeg/install\n"
        );
        let sh = shell(HostOs::Linux, MSYS);
        let mut expected = tool_lines(HostOs::Linux, HostArch::X64);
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
                "tar -xJf .ffmpeg/downloads/libass-0.17.5.tar.xz -C .ffmpeg/src",
                "[env] PKG_CONFIG_PATH=/ws/.ffmpeg/install/lib/pkgconfig",
                "[mkdir] .ffmpeg/install/include",
                "[mkdir] .ffmpeg/install/lib/pkgconfig",
            ]
            .map(str::to_owned),
        );
        expected.extend(lines(&vulkan_headers_steps(&pins, "/ws")));
        expected.extend(lines(&dav1d_steps(&pins, "/ws")));
        expected.extend(lines(&libass_steps(HostOs::Linux, &pins, "/ws", 4, &sh)));
        expected.extend(lines(&ffmpeg_steps(
            HostOs::Linux,
            HostArch::X64,
            &pins,
            "/ws",
            4,
            &sh,
        )));
        expected.push("readelf -d /ws/.ffmpeg/install/lib/libavcodec.so".to_owned());
        expected.push("readelf -d /ws/.ffmpeg/install/lib/libass.so".to_owned());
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
        let mut sys =
            complete(HostOs::Linux, HostArch::X64).with_uncreatable(&format!("{INSTALL}/include"));
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/install/include"));

        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_uncreatable(&format!("{INSTALL}/lib/pkgconfig"));
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/install/lib/pkgconfig"));

        let cp = line(&vulkan_headers_steps(&pins(), "/ws")[0]);
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_run(&cp, false, 0);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: `{cp}` failed\n"));

        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_unwritable(&format!("{INSTALL}/lib/pkgconfig/vulkan.pc"));
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.starts_with(
                "[FAILED] ffmpeg: cannot write .ffmpeg/install/lib/pkgconfig/vulkan.pc"
            )
        );
    }

    #[test]
    fn build_checks_the_install_names_on_macos() {
        let mut sys = complete(HostOs::MacOs, HostArch::X64);
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let otool = sys.commands.len() - 4 - clean_bindings_steps().len();
        assert_eq!(
            sys.commands[otool],
            "otool -L /ws/.ffmpeg/install/lib/libavcodec.dylib"
        );
        assert_eq!(
            sys.commands[otool + 1],
            "otool -l /ws/.ffmpeg/install/lib/libavcodec.dylib"
        );
        assert_eq!(
            sys.commands[otool + 2],
            "otool -L /ws/.ffmpeg/install/lib/libass.9.dylib"
        );
        assert_eq!(
            sys.commands[otool + 3],
            "otool -l /ws/.ffmpeg/install/lib/libass.dylib"
        );
    }

    #[test]
    fn a_failing_run_path_check_fails() {
        let check = line(&run_path_check(HostOs::MacOs, "/ws", "libavcodec.dylib").unwrap());
        let mut sys =
            complete(HostOs::MacOs, HostArch::X64).with_failed_capture(&check, "no such file");
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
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
        let check = line(&run_path_check(HostOs::MacOs, "/ws", "libavcodec.dylib").unwrap());
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_capture(
            &check,
            "Load command 9\n          cmd LC_RPATH\n         path /elsewhere (offset 12)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.contains("@loader_path"), "{out}");
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn macos_sets_the_dav1d_install_name_between_dav1d_and_ffmpeg() {
        let pins = pins();
        let mut sys = complete(HostOs::MacOs, HostArch::X64);
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let install = "meson install -C /ws/.ffmpeg/build/dav1d";
        let rename = "install_name_tool -id @rpath/libdav1d.7.dylib /ws/.ffmpeg/install/lib/libdav1d.7.dylib";
        let sh = shell(HostOs::MacOs, "");
        let configure = line(&ffmpeg_steps(HostOs::MacOs, HostArch::X64, &pins, "/ws", 4, &sh)[0]);
        let at = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        assert_eq!(at(rename), at(install) + 1);
        assert_eq!(at(&configure), at(rename) + 1);
    }

    #[test]
    fn only_macos_sets_an_install_name() {
        for os in [HostOs::Linux, HostOs::Windows] {
            let mut sys = complete(os, HostArch::X64);
            let _ = build_on(os, HostArch::X64, &mut sys);
            assert!(
                !sys.commands
                    .iter()
                    .any(|c| c.starts_with("install_name_tool"))
            );
        }
    }

    #[test]
    fn macos_fails_when_dav1d_installed_no_versioned_dylib() {
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_unreadable(".ffmpeg/install/lib");
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot list .ffmpeg/install/lib"));
        let mut sys = add_fake_patches(with_downloads(
            tools_ready(HostOs::MacOs, HostArch::X64, &[]),
            HostOs::MacOs,
        ))
        .with_file(&format!("{INSTALL}/lib/libfreetype.6.dylib"), "dylib")
        .with_file(&format!("{INSTALL}/lib/libharfbuzz.0.dylib"), "dylib")
        .with_file(&format!("{INSTALL}/lib/libfribidi.0.dylib"), "dylib")
        .with_file(&format!("{INSTALL}/lib/libass.9.dylib"), "dylib")
        .with_file(&format!("{INSTALL}/lib/libdav1d.dylib"), "link");
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: dav1d installed no versioned dylib in .ffmpeg/install/lib\n"
        );
        let mut sys = add_fake_patches(with_downloads(
            tools_ready(HostOs::MacOs, HostArch::X64, &[]),
            HostOs::MacOs,
        ));
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: FreeType installed no versioned dylib in .ffmpeg/install/lib\n"
        );
    }

    #[test]
    fn macos_rejects_an_absolute_dav1d_reference() {
        let check = line(&link_check(HostOs::MacOs, "/ws").unwrap());
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_capture(
            &check,
            "libavcodec.dylib:\n\t@rpath/libavcodec.61.dylib (compatibility version 61.0.0)\n\t/ws/.ffmpeg/install/lib/libdav1d.7.dylib (compatibility version 7.0.0)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.contains("/ws/.ffmpeg/install/lib/libdav1d.7.dylib"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_real_build_cleans_the_cached_bindings_last() {
        let mut sys = complete(HostOs::Linux, HostArch::X64);
        let (ok, _) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_failed_capture(
            "cargo clean -p ffmpeg-sys-next",
            "error: package ID specification `ffmpeg-sys-next` did not match any packages",
        );
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(sys.read_to_string(STAMP).unwrap(), stamp(&pins_text()));
    }

    #[test]
    fn a_failed_build_does_not_clean_the_bindings() {
        let bad = format!("{}#define CONFIG_GPL 1\n", config_h(HostOs::Linux));
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &bad);
        let _ = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!sys.commands.iter().any(|c| c.starts_with("cargo clean")));
    }

    #[test]
    fn a_workspace_path_with_whitespace_is_refused_before_anything_runs() {
        for root in ["/home/a b/koma", "/home/a\tb/koma", r"C:\Users\A B\koma"] {
            let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[]).with_root(root);
            let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys = complete(HostOs::Windows, HostArch::X64);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let sh = shell(HostOs::Windows, MSYS);
        let tar = format!(r"{MSYS}\usr\bin\tar.exe -xJf");
        let mut expected = tool_lines(HostOs::Windows, HostArch::X64);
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
            format!("{tar} .ffmpeg/downloads/libass-0.17.5.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/freetype-2.15.0.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/harfbuzz-15.2.0.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/fribidi-1.0.18.tar.xz -C .ffmpeg/src"),
            "[env] MSYSTEM=MSYS".to_owned(),
            "[env] MSYS2_PATH_TYPE=inherit".to_owned(),
            "[env] CHERE_INVOKING=1".to_owned(),
        ]);
        expected.extend(lines(&zlib_steps(&pins, r"C:\ws")));
        expected
            .push("[copy] .ffmpeg/install/lib/zlibstatic.lib .ffmpeg/install/lib/z.lib".to_owned());
        expected.push("[env] PKG_CONFIG_PATH=/c/ws/.ffmpeg/install/lib/pkgconfig".to_owned());
        expected.push("[env] PKG_CONFIG=C:\\msys64\\ucrt64\\bin\\pkgconf.exe".to_owned());
        expected.extend(lines(&freetype_steps(&pins, r"C:\ws")));
        expected.extend(lines(&harfbuzz_steps(&pins, r"C:\ws")));
        expected.extend(lines(&fribidi_steps(&pins, r"C:\ws")));
        expected.extend(lines(&libass_steps(
            HostOs::Windows,
            &pins,
            r"C:\ws",
            4,
            &sh,
        )));
        expected.extend(lines(&dav1d_steps(&pins, r"C:\ws")));
        expected.extend(lines(&ffmpeg_steps(
            HostOs::Windows,
            HostArch::X64,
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
        let mut sys = complete(HostOs::Windows, HostArch::X64).with_env("KOMA_MSYS2", r"D:\msys");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.contains(r"D:\msys\usr\bin\bash.exe"));
    }

    #[test]
    fn windows_build_needs_the_msys2_shell() {
        let mut sys = add_fake_patches(
            FakeSystem::default()
                .with_windows_root()
                .with_file(PINS_PATH, &pins_text()),
        );
        for tool in required_tools(HostOs::Windows, HostArch::X64) {
            sys = sys.with_capture(&format!("{} {}", tool.program, tool.version_arg), "");
        }
        sys = sys.with_capture(&format!(r"{MSYS}\ucrt64\bin\pkgconf.exe --version"), "");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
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
        let mut sys = tools_ready(
            HostOs::Windows,
            HostArch::X64,
            &["make", "nasm", "patch", "pkgconf"],
        );
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: missing tools: make (in MSYS2: pacman -S make); nasm (in MSYS2: pacman -S nasm); patch (in MSYS2: pacman -S patch); pkgconf (in MSYS2: pacman -S pkgconf)\n"
        );
    }

    #[test]
    fn windows_refuses_msys2_link_exe() {
        let link = format!(r"{MSYS}\usr\bin\link.exe");
        let mut sys = tools_ready(HostOs::Windows, HostArch::X64, &[]).with_file(&link, "");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!("[FAILED] ffmpeg: missing tools: {link} hides MSVC's link.exe (rename it)\n")
        );
        assert!(!sys.commands.iter().any(|c| c.starts_with("[remove]")));
    }

    #[test]
    fn windows_build_fails_without_a_zlib_static_library() {
        let mut sys = with_downloads(
            tools_ready(HostOs::Windows, HostArch::X64, &[]),
            HostOs::Windows,
        );
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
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
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_run(&setup, false, 0);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{setup}\x60 failed\n"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_failing_stack_step_stops_the_build() {
        let pins = pins();
        let linux_sh = shell(HostOs::Linux, MSYS);
        let windows_sh = shell(HostOs::Windows, MSYS);
        let macos_sh = shell(HostOs::MacOs, "");
        let windows_root = r"C:\ws";
        let cases: Vec<(HostOs, &Shell, &str, Step)> = vec![
            (
                HostOs::Linux,
                &linux_sh,
                "/ws",
                libass_steps(HostOs::Linux, &pins, "/ws", 4, &linux_sh)[0].clone(),
            ),
            (
                HostOs::Windows,
                &windows_sh,
                windows_root,
                freetype_steps(&pins, windows_root)[0].clone(),
            ),
            (
                HostOs::Windows,
                &windows_sh,
                windows_root,
                harfbuzz_steps(&pins, windows_root)[0].clone(),
            ),
            (
                HostOs::Windows,
                &windows_sh,
                windows_root,
                fribidi_steps(&pins, windows_root)[0].clone(),
            ),
            (
                HostOs::Windows,
                &windows_sh,
                windows_root,
                libass_steps(HostOs::Windows, &pins, windows_root, 4, &windows_sh)[0].clone(),
            ),
            (
                HostOs::Windows,
                &windows_sh,
                windows_root,
                dav1d_steps(&pins, windows_root)[0].clone(),
            ),
            (
                HostOs::MacOs,
                &macos_sh,
                "/ws",
                freetype_steps(&pins, "/ws")[0].clone(),
            ),
            (
                HostOs::MacOs,
                &macos_sh,
                "/ws",
                harfbuzz_steps(&pins, "/ws")[0].clone(),
            ),
            (
                HostOs::MacOs,
                &macos_sh,
                "/ws",
                fribidi_steps(&pins, "/ws")[0].clone(),
            ),
            (
                HostOs::MacOs,
                &macos_sh,
                "/ws",
                libass_steps(HostOs::MacOs, &pins, "/ws", 4, &macos_sh)[0].clone(),
            ),
            (
                HostOs::MacOs,
                &macos_sh,
                "/ws",
                dav1d_steps(&pins, "/ws")[0].clone(),
            ),
        ];
        for (os, sh, root, step) in cases {
            let step_line = line(&step);
            let ffmpeg_configure = line(&ffmpeg_steps(os, HostArch::X64, &pins, root, 4, sh)[0]);
            let mut sys = complete(os, HostArch::X64).with_run(&step_line, false, 0);
            let (ok, out) = build_on(os, HostArch::X64, &mut sys);
            assert!(!ok, "{os:?}");
            assert_eq!(
                out,
                format!("[FAILED] ffmpeg: \x60{step_line}\x60 failed\n"),
                "{os:?}"
            );
            assert!(sys.read_to_string(STAMP).is_err(), "{os:?}");
            assert!(!sys.commands.contains(&ffmpeg_configure), "{os:?}");
        }
    }

    #[test]
    fn a_failing_install_name_fix_fails_naming_the_command() {
        let fix = line(&install_name_step("/ws", "libfreetype.6.dylib"));
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_run(&fix, false, 0);
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{fix}\x60 failed\n"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_failing_unpack_fails() {
        let tar = "tar -xJf .ffmpeg/downloads/ffmpeg-9.1.tar.xz -C .ffmpeg/src";
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_run(tar, false, 0);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{tar}\x60 failed\n"));
    }

    #[test]
    fn a_failing_zlib_step_fails() {
        let configure = line(&zlib_steps(&pins(), r"C:\ws")[0]);
        let mut sys = complete(HostOs::Windows, HostArch::X64).with_run(&configure, false, 0);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            format!("[FAILED] ffmpeg: \x60{configure}\x60 failed\n")
        );
    }

    #[test]
    fn a_failing_ffmpeg_step_fails() {
        let sh = shell(HostOs::Linux, MSYS);
        let make = line(&ffmpeg_steps(HostOs::Linux, HostArch::X64, &pins(), "/ws", 4, &sh)[1]);
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_run(&make, false, 0);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: \x60{make}\x60 failed\n"));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn a_bad_config_h_fails_without_writing_the_stamp() {
        let bad = format!("{}#define CONFIG_GPL 1\n", config_h(HostOs::Linux));
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &bad);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: config.h enables GPL (CONFIG_GPL is 1)\n"
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn several_config_problems_are_joined() {
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), "");
        let (_, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(out.contains("dav1d support (CONFIG_LIBDAV1D is not 1); config.h lacks zlib"));
    }

    #[test]
    fn a_missing_config_h_fails() {
        let mut sys = with_downloads(
            tools_ready(HostOs::Linux, HostArch::X64, &[]),
            HostOs::Linux,
        );
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read .ffmpeg/src/ffmpeg-9.1/config.h: .ffmpeg/src/ffmpeg-9.1/config.h\n"
        );
    }

    #[test]
    fn a_missing_config_components_h_fails() {
        let mut sys = with_downloads(
            tools_ready(HostOs::Linux, HostArch::X64, &[]),
            HostOs::Linux,
        )
        .with_file(
            &format!("{SRC}/ffmpeg-9.1/config.h"),
            &config_h(HostOs::Linux),
        );
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: cannot read .ffmpeg/src/ffmpeg-9.1/config_components.h: .ffmpeg/src/ffmpeg-9.1/config_components.h\n"
        );
    }

    #[test]
    fn a_missing_opus_decoder_fails() {
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_file(
            &format!("{SRC}/ffmpeg-9.1/config_components.h"),
            "#define CONFIG_OPUS_DECODER 0\n",
        );
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.contains("the Opus decoder (CONFIG_OPUS_DECODER is not 1)"));
    }

    #[test]
    fn a_missing_runpath_fails_without_writing_the_stamp() {
        let check = line(&link_check(HostOs::Linux, "/ws").unwrap());
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_capture(&check, " 0x0001 (NEEDED) libdav1d.so\n");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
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
        let mut sys =
            complete(HostOs::Linux, HostArch::X64).with_failed_capture(&check, "no such file");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with(
            "[FAILED] ffmpeg: \x60readelf -d /ws/.ffmpeg/install/lib/libavcodec.so\x60 failed"
        ));
    }

    #[test]
    fn an_unwritable_stamp_fails() {
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_unwritable(STAMP);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot write .ffmpeg/install/koma-ffmpeg.stamp"));
    }

    #[test]
    fn an_undeletable_folder_fails() {
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[]).with_unwritable(SRC);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot remove .ffmpeg/src"));
    }

    #[test]
    fn an_uncreatable_source_folder_fails() {
        let mut sys = with_downloads(
            tools_ready(HostOs::Linux, HostArch::X64, &[]),
            HostOs::Linux,
        )
        .with_uncreatable(SRC);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/src"));
    }

    #[test]
    fn windows_build_fails_when_the_library_folder_cannot_be_listed() {
        let mut sys =
            complete(HostOs::Windows, HostArch::X64).with_unreadable(".ffmpeg/install/lib");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot list .ffmpeg/install/lib"));
    }

    #[test]
    fn windows_build_fails_when_z_lib_cannot_be_written() {
        let mut sys =
            complete(HostOs::Windows, HostArch::X64).with_unwritable(".ffmpeg/install/lib/z.lib");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot copy zlibstatic.lib to z.lib"));
    }

    #[test]
    fn an_uncreatable_folder_fails() {
        let mut sys = tools_ready(HostOs::Linux, HostArch::X64, &[]).with_uncreatable(DOWNLOADS);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot create .ffmpeg/downloads"));
    }

    #[test]
    fn build_fetches_only_the_archives_the_os_builds() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
            let mut sys = fresh_downloads(os, HostArch::X64, MSYS);
            let (ok, out) = build_on(os, HostArch::X64, &mut sys);
            assert!(ok, "{os:?}: {out}");
            let expected: Vec<String> = archive_list(os, &pins())
                .iter()
                .map(|(_, archive, _)| {
                    format!(
                        "curl -fsSL --retry 3 -o {DOWNLOADS}/{} {}",
                        archive.file_name(),
                        archive.url
                    )
                })
                .collect();
            let curls: Vec<String> = sys
                .commands
                .iter()
                .filter(|command| command.starts_with("curl -fsSL"))
                .cloned()
                .collect();
            assert_eq!(curls, expected, "{os:?}");
            let tars: Vec<&String> = sys
                .commands
                .iter()
                .filter(|command| {
                    command.contains(".ffmpeg/downloads/") && command.contains("-C .ffmpeg/src")
                })
                .collect();
            assert_eq!(tars.len(), expected.len(), "{os:?}");
            for (_, archive, _) in archive_list(os, &pins()) {
                let name = archive.file_name();
                assert!(
                    sys.commands
                        .iter()
                        .any(|command| command.contains(name)
                            && command.contains("-C .ffmpeg/src")),
                    "{os:?}: {name}"
                );
            }
        }
    }

    #[test]
    fn build_runs_the_libass_stack_before_ffmpeg() {
        let pins = pins();
        let pos = |sys: &FakeSystem, wanted: &str| {
            sys.commands
                .iter()
                .position(|command| command == wanted)
                .unwrap()
        };

        let sh = shell(HostOs::Linux, MSYS);
        let mut sys = complete(HostOs::Linux, HostArch::X64);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert!(
            !sys.commands
                .iter()
                .any(|command| command.contains(".ffmpeg/build/freetype")
                    || command.contains(".ffmpeg/build/harfbuzz")
                    || command.contains(".ffmpeg/build/fribidi"))
        );
        let dav1d_setup = line(&dav1d_steps(&pins, "/ws")[0]);
        let libass_lines = lines(&libass_steps(HostOs::Linux, &pins, "/ws", 4, &sh));
        let ffmpeg_configure =
            line(&ffmpeg_steps(HostOs::Linux, HostArch::X64, &pins, "/ws", 4, &sh)[0]);
        assert!(pos(&sys, &dav1d_setup) < pos(&sys, &libass_lines[0]));
        assert!(pos(&sys, &libass_lines[0]) < pos(&sys, &libass_lines[4]));
        assert!(pos(&sys, &libass_lines[4]) < pos(&sys, &ffmpeg_configure));

        let root = r"C:\ws";
        let sh = shell(HostOs::Windows, MSYS);
        let mut sys = complete(HostOs::Windows, HostArch::X64);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let freetype_setup = line(&freetype_steps(&pins, root)[0]);
        let harfbuzz_setup = line(&harfbuzz_steps(&pins, root)[0]);
        let fribidi_setup = line(&fribidi_steps(&pins, root)[0]);
        let libass_lines = lines(&libass_steps(HostOs::Windows, &pins, root, 4, &sh));
        let dav1d_setup = line(&dav1d_steps(&pins, root)[0]);
        let ffmpeg_configure =
            line(&ffmpeg_steps(HostOs::Windows, HostArch::X64, &pins, root, 4, &sh)[0]);
        assert!(pos(&sys, &freetype_setup) < pos(&sys, &harfbuzz_setup));
        assert!(pos(&sys, &harfbuzz_setup) < pos(&sys, &fribidi_setup));
        assert!(pos(&sys, &fribidi_setup) < pos(&sys, &libass_lines[0]));
        assert!(pos(&sys, &libass_lines[0]) < pos(&sys, &libass_lines[4]));
        assert!(pos(&sys, &libass_lines[4]) < pos(&sys, &dav1d_setup));
        assert!(pos(&sys, &dav1d_setup) < pos(&sys, &ffmpeg_configure));

        let sh = shell(HostOs::MacOs, "");
        let mut sys = complete(HostOs::MacOs, HostArch::X64);
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let freetype_install = line(&freetype_steps(&pins, "/ws")[1]);
        let freetype_fix = line(&install_name_step("/ws", "libfreetype.6.dylib"));
        let harfbuzz_setup = line(&harfbuzz_steps(&pins, "/ws")[0]);
        let harfbuzz_install = line(&harfbuzz_steps(&pins, "/ws")[1]);
        let harfbuzz_fix = line(&install_name_step("/ws", "libharfbuzz.0.dylib"));
        let fribidi_setup = line(&fribidi_steps(&pins, "/ws")[0]);
        let fribidi_install = line(&fribidi_steps(&pins, "/ws")[1]);
        let fribidi_fix = line(&install_name_step("/ws", "libfribidi.0.dylib"));
        let libass_lines = lines(&libass_steps(HostOs::MacOs, &pins, "/ws", 4, &sh));
        let libass_fix = line(&install_name_step("/ws", "libass.9.dylib"));
        let dav1d_setup = line(&dav1d_steps(&pins, "/ws")[0]);
        let ffmpeg_configure =
            line(&ffmpeg_steps(HostOs::MacOs, HostArch::X64, &pins, "/ws", 4, &sh)[0]);
        assert!(pos(&sys, &freetype_install) < pos(&sys, &freetype_fix));
        assert!(pos(&sys, &freetype_fix) < pos(&sys, &harfbuzz_setup));
        assert!(pos(&sys, &harfbuzz_install) < pos(&sys, &harfbuzz_fix));
        assert!(pos(&sys, &harfbuzz_fix) < pos(&sys, &fribidi_setup));
        assert!(pos(&sys, &fribidi_install) < pos(&sys, &fribidi_fix));
        assert!(pos(&sys, &fribidi_fix) < pos(&sys, &libass_lines[0]));
        assert!(pos(&sys, &libass_lines[0]) < pos(&sys, &libass_lines[4]));
        assert!(pos(&sys, &libass_lines[6]) < pos(&sys, &libass_fix));
        assert!(pos(&sys, &libass_fix) < pos(&sys, &dav1d_setup));
        assert!(pos(&sys, &dav1d_setup) < pos(&sys, &ffmpeg_configure));
    }

    #[test]
    fn a_bad_libass_patch_hash_fails_before_building() {
        let pins = pins();
        for entry in &pins.libass_patches {
            let patch_path = entry.path();
            let mut sys = complete(HostOs::Linux, HostArch::X64).with_file(&patch_path, "corrupt");
            let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
            assert!(!ok);
            assert_eq!(
                out,
                format!(
                    "[FAILED] ffmpeg: {patch_path} has SHA-256 {}, expected {}\n",
                    sha256_hex(b"corrupt"),
                    entry.sha256
                )
            );
            assert!(sys.commands.is_empty());
            let mut sys = complete(HostOs::Linux, HostArch::X64).with_unreadable(&patch_path);
            let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
            assert!(!ok);
            assert!(
                out.starts_with(&format!(
                    "[FAILED] ffmpeg: cannot read patch file {patch_path}"
                )),
                "{out}"
            );
            assert!(sys.commands.is_empty());
        }
    }

    #[test]
    fn a_failed_libass_config_check_fails_without_stamp() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
            let path = if os == HostOs::Windows {
                format!("{BUILD}/libass/config.h")
            } else {
                format!("{SRC}/libass-0.17.5/config.h")
            };
            let mut sys = complete(os, HostArch::X64).with_file(&path, "#define CONFIG_ASM 0\n");
            let (ok, out) = build_on(os, HostArch::X64, &mut sys);
            assert!(!ok, "{os:?}");
            assert!(out.contains("font provider"), "{os:?}: {out}");
            assert!(out.contains("CONFIG_ASM"), "{os:?}: {out}");
            assert!(sys.read_to_string(STAMP).is_err(), "{os:?}");
        }
    }

    #[test]
    fn a_missing_libass_config_h_fails_with_the_os_path() {
        for (os, path) in [
            (HostOs::Linux, format!("{SRC}/libass-0.17.5/config.h")),
            (HostOs::Windows, format!("{BUILD}/libass/config.h")),
        ] {
            let mut sys = with_downloads(tools_ready(os, HostArch::X64, &[]), os)
                .with_file(&format!("{SRC}/ffmpeg-9.1/config.h"), &config_h(os))
                .with_file(
                    &format!("{SRC}/ffmpeg-9.1/config_components.h"),
                    &config_components_h(os),
                );
            if os == HostOs::Windows {
                sys = sys.with_file(&format!("{INSTALL}/lib/zlibstatic.lib"), "lib");
            }
            let (ok, out) = build_on(os, HostArch::X64, &mut sys);
            assert!(!ok, "{os:?}");
            assert_eq!(
                out,
                format!("[FAILED] ffmpeg: cannot read {path}: {path}\n"),
                "{os:?}"
            );
        }
    }

    #[test]
    fn macos_fixes_each_stack_dylib_before_libass() {
        let pins = pins();
        let sh = shell(HostOs::MacOs, "");
        let mut sys = complete(HostOs::MacOs, HostArch::X64);
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let at = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        let freetype_install = line(&freetype_steps(&pins, "/ws")[1]);
        let freetype_fix = line(&install_name_step("/ws", "libfreetype.6.dylib"));
        let harfbuzz_setup = line(&harfbuzz_steps(&pins, "/ws")[0]);
        let harfbuzz_install = line(&harfbuzz_steps(&pins, "/ws")[1]);
        let harfbuzz_fix = line(&install_name_step("/ws", "libharfbuzz.0.dylib"));
        let fribidi_setup = line(&fribidi_steps(&pins, "/ws")[0]);
        let fribidi_install = line(&fribidi_steps(&pins, "/ws")[1]);
        let fribidi_fix = line(&install_name_step("/ws", "libfribidi.0.dylib"));
        let libass_lines = lines(&libass_steps(HostOs::MacOs, &pins, "/ws", 4, &sh));
        let libass_fix = line(&install_name_step("/ws", "libass.9.dylib"));
        let dav1d_setup = line(&dav1d_steps(&pins, "/ws")[0]);
        assert_eq!(at(&freetype_fix), at(&freetype_install) + 1);
        assert!(at(&freetype_fix) < at(&harfbuzz_setup));
        assert_eq!(at(&harfbuzz_fix), at(&harfbuzz_install) + 1);
        assert!(at(&harfbuzz_fix) < at(&fribidi_setup));
        assert_eq!(at(&fribidi_fix), at(&fribidi_install) + 1);
        assert!(at(&fribidi_fix) < at(&libass_lines[0]));
        assert_eq!(at(&libass_fix), at(&libass_lines[7]) + 1);
        assert!(at(&libass_fix) < at(&dav1d_setup));
        assert!(
            sys.commands
                .contains(&"otool -l /ws/.ffmpeg/install/lib/libass.dylib".to_owned())
        );
    }

    #[test]
    fn windows_sets_native_pkgconf_for_meson() {
        let mut sys = complete(HostOs::Windows, HostArch::X64);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert!(
            sys.commands
                .contains(&r"[env] PKG_CONFIG=C:\msys64\ucrt64\bin\pkgconf.exe".to_owned())
        );
        let mut sys = complete_at(HostOs::Windows, HostArch::X64, r"D:\msys")
            .with_env("KOMA_MSYS2", r"D:\msys");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert!(
            sys.commands
                .contains(&r"[env] PKG_CONFIG=D:\msys\ucrt64\bin\pkgconf.exe".to_owned())
        );
    }

    #[test]
    fn windows_checks_the_installed_dlls() {
        let with_dlls = |dlls: &[&str]| {
            let mut sys = with_downloads(
                tools_ready(HostOs::Windows, HostArch::X64, &[]),
                HostOs::Windows,
            )
            .with_file(
                &format!("{SRC}/ffmpeg-9.1/config.h"),
                &config_h(HostOs::Windows),
            )
            .with_file(
                &format!("{SRC}/ffmpeg-9.1/config_components.h"),
                &config_components_h(HostOs::Windows),
            )
            .with_file(
                &format!("{BUILD}/libass/config.h"),
                &libass_config_h(HostOs::Windows),
            )
            .with_file(&format!("{INSTALL}/lib/zlibstatic.lib"), "lib");
            for dll in dlls {
                sys = sys.with_file(&format!("{INSTALL}/bin/{dll}"), "dll");
            }
            sys
        };
        let mut sys = with_dlls(&["ass-9.dll", "fribidi-0.dll"]);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        let mut sys = with_dlls(&["ass-9.dll"]);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: FriBidi installed no fribidi*.dll in bin\n"
        );
        let mut sys = with_dlls(&["fribidi-0.dll"]);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: libass installed no ass*.dll in bin\n"
        );
        let mut sys = with_dlls(&[]);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.contains("libass installed no ass*.dll in bin"));
        assert!(out.contains("FriBidi installed no fribidi*.dll in bin"));
        let mut sys =
            complete(HostOs::Windows, HostArch::X64).with_unreadable(".ffmpeg/install/bin");
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(out.starts_with("[FAILED] ffmpeg: cannot list .ffmpeg/install/bin"));
    }

    #[test]
    fn windows_missing_ucrt64_pkgconf_fails_with_hint() {
        let mut sys = tools_ready_at(HostOs::Windows, HostArch::X64, &["ucrt64-pkgconf"], MSYS);
        let (ok, out) = build_on(HostOs::Windows, HostArch::X64, &mut sys);
        assert!(!ok);
        let missing = format!(
            "{} ({})",
            windows_pkgconf_path(HostArch::X64, MSYS),
            windows_pkgconf_hint(HostArch::X64)
        );
        assert_eq!(out, format!("[FAILED] ffmpeg: missing tools: {missing}\n"));
        assert!(!sys.commands.iter().any(|c| c.starts_with("[remove]")));
        assert!(!sys.commands.iter().any(|c| c.starts_with("curl -fsSL")));
    }

    #[test]
    fn windows_arm64_build_uses_clangarm64_pkgconf_clang_and_clang_cc_for_dav1d() {
        let pins = pins();
        let mut sys = complete(HostOs::Windows, HostArch::Arm64);
        let (ok, out) = build_on(HostOs::Windows, HostArch::Arm64, &mut sys);
        assert!(ok, "{out}");
        let sh = shell(HostOs::Windows, MSYS);
        let mut expected = tool_lines(HostOs::Windows, HostArch::Arm64);
        for tool in ["clang --version", "clang-cl --version"] {
            assert!(expected.contains(&tool.to_owned()), "{tool}");
        }
        assert!(expected.contains(&format!(
            "{} --version",
            windows_pkgconf_path(HostArch::Arm64, MSYS)
        )));
        let tar = format!(r"{MSYS}\usr\bin\tar.exe -xJf");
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
            format!("{tar} .ffmpeg/downloads/libass-0.17.5.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/freetype-2.15.0.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/harfbuzz-15.2.0.tar.xz -C .ffmpeg/src"),
            format!("{tar} .ffmpeg/downloads/fribidi-1.0.18.tar.xz -C .ffmpeg/src"),
            "[env] MSYSTEM=MSYS".to_owned(),
            "[env] MSYS2_PATH_TYPE=inherit".to_owned(),
            "[env] CHERE_INVOKING=1".to_owned(),
        ]);
        expected.extend(lines(&zlib_steps(&pins, r"C:\ws")));
        expected
            .push("[copy] .ffmpeg/install/lib/zlibstatic.lib .ffmpeg/install/lib/z.lib".to_owned());
        expected.push("[env] PKG_CONFIG_PATH=/c/ws/.ffmpeg/install/lib/pkgconfig".to_owned());
        expected.push("[env] PKG_CONFIG=C:\\msys64\\clangarm64\\bin\\pkgconf.exe".to_owned());
        expected.extend(lines(&freetype_steps(&pins, r"C:\ws")));
        expected.extend(lines(&harfbuzz_steps(&pins, r"C:\ws")));
        expected.extend(lines(&fribidi_steps(&pins, r"C:\ws")));
        expected.extend(lines(&libass_steps(
            HostOs::Windows,
            &pins,
            r"C:\ws",
            4,
            &sh,
        )));
        expected.push("[env] CC=clang-cl".to_owned());
        expected.extend(lines(&dav1d_steps(&pins, r"C:\ws")));
        expected.push("[env] CC=cl".to_owned());
        let ffmpeg = ffmpeg_steps(HostOs::Windows, HostArch::Arm64, &pins, r"C:\ws", 4, &sh);
        let configure = &ffmpeg[0].args;
        let arch_at = configure
            .iter()
            .position(|arg| arg == "--arch=aarch64")
            .unwrap();
        assert_eq!(configure[arch_at + 1], "--as=clang");
        expected.extend(lines(&ffmpeg));
        expected.extend(lines(&clean_bindings_steps()));
        assert_eq!(sys.commands, expected);
        assert_eq!(sys.read_to_string(STAMP).unwrap(), stamp(&pins_text()));
        // `CC=cl` is restored before FFmpeg's configure.
        let at = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        assert_eq!(
            at("[env] CC=cl"),
            at("[env] CC=clang-cl") + 1 + dav1d_steps(&pins, r"C:\ws").len()
        );
        assert!(
            at("[env] CC=cl") < at(&line(&ffmpeg[0])),
            "FFmpeg configure comes after CC is restored"
        );
    }

    #[test]
    fn windows_arm64_missing_clang_tools_and_pkgconf_fail_with_hints() {
        let mut sys = tools_ready(HostOs::Windows, HostArch::Arm64, &["clang", "clang-cl"]);
        let (ok, out) = build_on(HostOs::Windows, HostArch::Arm64, &mut sys);
        assert!(!ok);
        assert_eq!(
            out,
            "[FAILED] ffmpeg: missing tools: clang (install LLVM's clang and add it to PATH); clang-cl (install LLVM's clang and add it to PATH)\n"
        );
        let mut sys = tools_ready_at(
            HostOs::Windows,
            HostArch::Arm64,
            &["clangarm64-pkgconf"],
            MSYS,
        );
        let (ok, out) = build_on(HostOs::Windows, HostArch::Arm64, &mut sys);
        assert!(!ok);
        let missing = format!(
            "{} ({})",
            windows_pkgconf_path(HostArch::Arm64, MSYS),
            windows_pkgconf_hint(HostArch::Arm64)
        );
        assert_eq!(out, format!("[FAILED] ffmpeg: missing tools: {missing}\n"));
        assert!(!sys.commands.iter().any(|c| c.starts_with("[remove]")));
        assert!(!sys.commands.iter().any(|c| c.starts_with("curl -fsSL")));
    }

    #[test]
    fn windows_arm64_restores_cc_cl_when_dav1d_fails() {
        let pins = pins();
        let setup = line(&dav1d_steps(&pins, r"C:\ws")[0]);
        let mut sys = complete(HostOs::Windows, HostArch::Arm64).with_run(&setup, false, 0);
        let (ok, out) = build_on(HostOs::Windows, HostArch::Arm64, &mut sys);
        assert!(!ok);
        assert_eq!(out, format!("[FAILED] ffmpeg: `{setup}` failed\n"));
        let at = |wanted: &str| sys.commands.iter().position(|c| c == wanted).unwrap();
        let set = at("[env] CC=clang-cl");
        let restored = at("[env] CC=cl");
        assert!(set < restored);
        assert_eq!(restored, at(&setup) + 1);
        let sh = shell(HostOs::Windows, MSYS);
        let configure =
            line(&ffmpeg_steps(HostOs::Windows, HostArch::Arm64, &pins, r"C:\ws", 4, &sh)[0]);
        assert!(!sys.commands.contains(&configure));
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn the_banner_names_libass() {
        let mut sys = complete(HostOs::Linux, HostArch::X64);
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(ok, "{out}");
        assert_eq!(
            out,
            "[ok] ffmpeg: built FFmpeg 9.1 and the libass stack into .ffmpeg/install\n"
        );
    }

    #[test]
    fn a_failing_libass_link_check_or_run_path_fails_without_stamp() {
        let linux_check = line(&libass_link_check(HostOs::Linux, "/ws", "").unwrap());
        let mut sys = complete(HostOs::Linux, HostArch::X64).with_capture(&linux_check, "");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.contains("libass.so does not link the shared FriBidi"),
            "{out}"
        );
        assert!(sys.read_to_string(STAMP).is_err());
        let mut sys = complete(HostOs::Linux, HostArch::X64)
            .with_failed_capture(&linux_check, "no such file");
        let (ok, out) = build_on(HostOs::Linux, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.contains("readelf -d /ws/.ffmpeg/install/lib/libass.so"),
            "{out}"
        );

        let mac_check = line(&libass_link_check(HostOs::MacOs, "/ws", "libass.9.dylib").unwrap());
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_capture(
            &mac_check,
            "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.contains("libass.dylib does not link the shared FriBidi"),
            "{out}"
        );
        assert!(sys.read_to_string(STAMP).is_err());

        let mac_run_path = line(&run_path_check(HostOs::MacOs, "/ws", "libass.dylib").unwrap());
        let mut sys = complete(HostOs::MacOs, HostArch::X64).with_capture(
            &mac_run_path,
            "Load command 9\n          cmd LC_RPATH\n         path /elsewhere (offset 12)\n",
        );
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.contains("libass.dylib has no LC_RPATH of @loader_path"),
            "{out}"
        );
        assert!(sys.read_to_string(STAMP).is_err());

        let mut sys = complete(HostOs::MacOs, HostArch::X64)
            .with_failed_capture(&mac_run_path, "no such file");
        let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
        assert!(!ok);
        assert!(
            out.contains("`otool -l /ws/.ffmpeg/install/lib/libass.dylib` failed"),
            "{out}"
        );
        assert!(sys.read_to_string(STAMP).is_err());
    }

    #[test]
    fn macos_requires_each_stack_dylib() {
        for (missing, files) in [
            (
                "FreeType",
                vec![
                    "libharfbuzz.0.dylib",
                    "libfribidi.0.dylib",
                    "libass.9.dylib",
                ],
            ),
            (
                "HarfBuzz",
                vec![
                    "libfreetype.6.dylib",
                    "libfribidi.0.dylib",
                    "libass.9.dylib",
                ],
            ),
            (
                "FriBidi",
                vec![
                    "libfreetype.6.dylib",
                    "libharfbuzz.0.dylib",
                    "libass.9.dylib",
                ],
            ),
            (
                "libass",
                vec![
                    "libfreetype.6.dylib",
                    "libharfbuzz.0.dylib",
                    "libfribidi.0.dylib",
                ],
            ),
        ] {
            let mut sys = with_downloads(
                tools_ready(HostOs::MacOs, HostArch::X64, &[]),
                HostOs::MacOs,
            );
            for file in files {
                sys = sys.with_file(&format!("{INSTALL}/lib/{file}"), "dylib");
            }
            let (ok, out) = build_on(HostOs::MacOs, HostArch::X64, &mut sys);
            assert!(!ok, "{missing}");
            assert_eq!(
                out,
                format!(
                    "[FAILED] ffmpeg: {missing} installed no versioned dylib in .ffmpeg/install/lib\n"
                )
            );
        }
    }
}
