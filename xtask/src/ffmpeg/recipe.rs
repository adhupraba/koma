//! The build recipe: the commands, checks and tool lists of the FFmpeg and libass stack build, as pure
//! functions.

use super::pins::{Archive, Pins};
use crate::tools::{HostArch, HostOs};

/// Downloaded archives, relative to the workspace root.
pub const DOWNLOADS: &str = ".ffmpeg/downloads";
/// Unpacked sources.
pub const SRC: &str = ".ffmpeg/src";
/// Build folders.
pub const BUILD: &str = ".ffmpeg/build";
/// The install prefix.
pub const INSTALL: &str = ".ffmpeg/install";
/// The stamp file: the hash of the pin file the installed build was made from.
pub const STAMP: &str = ".ffmpeg/install/koma-ffmpeg.stamp";
/// The programs the Windows build runs through MSYS2's shell.
pub const WINDOWS_MSYS_PROGRAMS: [&str; 4] = ["make", "nasm", "patch", "pkgconf"];

/// The native MSYS2 `pkgconf.exe` that Meson uses on Windows for `arch`, under `msys2_root`.
///
/// Meson on Windows uses the native `pkgconf.exe` because MSYS's `msys-2.0` pkgconf splits
/// `PKG_CONFIG_PATH` on `:` and cannot read Windows `.pc` paths. V-105 (confirmed 2026-12-21, PR #74
/// run 50774081272): the x64 `ucrt64` pkgconf path. V-132 (confirmed 2026-12-31, CI run
/// 52979423655): the arm64 `clangarm64` pkgconf path.
#[must_use]
pub fn windows_pkgconf_path(arch: HostArch, msys2_root: &str) -> String {
    let environment = match arch {
        HostArch::X64 => "ucrt64",
        HostArch::Arm64 => "clangarm64",
    };
    format!(r"{msys2_root}\{environment}\bin\pkgconf.exe")
}

/// The pacman advice for the native MSYS2 `pkgconf` Meson uses on Windows for `arch`.
///
/// V-105 (confirmed 2026-12-21, PR #74 run 50774081272): the x64 UCRT64 package. V-132 (confirmed
/// 2026-12-31, CI run 52979423655): the arm64 `clangarm64` package.
#[must_use]
pub fn windows_pkgconf_hint(arch: HostArch) -> &'static str {
    match arch {
        HostArch::X64 => "pacman -S mingw-w64-ucrt-x86_64-pkgconf",
        HostArch::Arm64 => "pacman -S mingw-w64-clang-aarch64-pkgconf",
    }
}

/// The C compiler environment dav1d's Meson setup needs on `os` and `arch`, if any.
///
/// Windows arm64 compiles dav1d with `clang-cl`; every other target uses the default compiler.
#[must_use]
pub fn dav1d_cc(os: HostOs, arch: HostArch) -> Option<&'static str> {
    (os == HostOs::Windows && arch == HostArch::Arm64).then_some("clang-cl")
}

/// One command to run: a program and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The program to start.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
}

/// The shell that runs FFmpeg's configure and make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    /// The shell program.
    pub program: String,
    /// Whether it must be started as a login shell (MSYS2 needs this for its environment).
    pub login: bool,
}

/// A program the build needs, with the advice shown when it is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// The program name.
    pub program: &'static str,
    /// The argument that makes it print its version and exit.
    pub version_arg: &'static str,
    /// How to install it.
    pub hint: &'static str,
}

/// The shell for `os`: `sh` on Linux and macOS, the MSYS2 bash on Windows.
#[must_use]
pub fn shell(os: HostOs, msys2_root: &str) -> Shell {
    match os {
        HostOs::Windows => Shell {
            program: format!("{msys2_root}\\usr\\bin\\bash.exe"),
            login: true,
        },
        HostOs::Linux | HostOs::MacOs => Shell {
            program: "sh".to_owned(),
            login: false,
        },
    }
}

/// Runs `command` in `dir` through `shell`; no word needs quoting because they are passed as arguments.
#[must_use]
pub fn in_dir(shell: &Shell, dir: &str, command: &[String]) -> Step {
    let mut args = Vec::new();
    if shell.login {
        args.push("-l".to_owned());
    }
    args.push("-c".to_owned());
    args.push(r#"cd "$1" && shift && exec "$@""#.to_owned());
    args.push("sh".to_owned());
    args.push(dir.to_owned());
    args.extend(command.iter().cloned());
    Step {
        program: shell.program.clone(),
        args,
    }
}

/// Converts a Windows drive path to its MSYS2 form (`C:\a b\c` to `/c/a b/c`); other paths stay as they are.
#[must_use]
pub fn msys_path(path: &str) -> String {
    let mut chars = path.chars();
    match (chars.next(), chars.next()) {
        (Some(drive), Some(':')) if drive.is_ascii_alphabetic() => {
            let rest = chars.as_str().replace('\\', "/");
            format!("/{}{}", drive.to_ascii_lowercase(), rest)
        }
        _ => path.to_owned(),
    }
}

/// The separator of `root`: a backslash when it holds one (a Windows path), else a slash.
fn separator(root: &str) -> char {
    if root.contains('\\') { '\\' } else { '/' }
}

/// `relative` (written with slashes) below `root`, with the separator of `root`.
fn below(root: &str, relative: &str) -> String {
    let separator = separator(root);
    format!(
        "{root}{separator}{}",
        relative.replace('/', &separator.to_string())
    )
}

fn step(program: &str, args: &[String]) -> Step {
    Step {
        program: program.to_owned(),
        args: args.to_vec(),
    }
}

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// The commands that build and install dav1d into the prefix.
#[must_use]
pub fn dav1d_steps(pins: &Pins, root: &str) -> Vec<Step> {
    let separator = separator(root);
    let build = below(root, &format!("{BUILD}/dav1d"));
    let source = format!("{}{separator}{}", below(root, SRC), pins.dav1d.folder());
    let mut setup = vec![
        "setup".to_owned(),
        build.clone(),
        source,
        format!("--prefix={}", below(root, INSTALL)),
    ];
    setup.extend(pins.dav1d_options.iter().cloned());
    vec![
        step("meson", &setup),
        step("meson", &["install".to_owned(), "-C".to_owned(), build]),
    ]
}

/// The versioned dylib with `prefix` (`libdav1d.7.dylib` for `libdav1d.`, `libass.9.dylib` for `libass.`), not
/// the unversioned symlink.
#[must_use]
pub fn dylib_name(prefix: &str, lib_listing: &[String]) -> Option<String> {
    lib_listing
        .iter()
        .find(|name| {
            // `libdav1d.dylib` has no version between the dots, so it does not match.
            name.strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(".dylib"))
                .is_some_and(|version| !version.is_empty())
        })
        .cloned()
}

/// The command that gives the installed dylib `name` an `@rpath` install name (macOS only).
///
/// Meson's install step rewrites the id of every dylib to its absolute path, which FFmpeg would then record;
/// autotools libass also records an absolute install name, fixed the same way; its configure adds
/// `-Wl,-rpath,@loader_path` so its `@rpath` dependencies resolve next to it.
/// [Verify] V-99: macOS install names and `LC_RPATH` (`@loader_path`) for Meson-built `FreeType`, `HarfBuzz`
/// and `FriBidi` and autotools libass.
#[must_use]
pub fn install_name_step(root: &str, name: &str) -> Step {
    step(
        "install_name_tool",
        &[
            "-id".to_owned(),
            format!("@rpath/{name}"),
            below(root, &format!("{INSTALL}/lib/{name}")),
        ],
    )
}

/// The commands that build and install a Meson stack library into the prefix.
///
/// Every Meson setup disables wraps and auto features and receives the prefix's pkg-config directory in native
/// path form, so no unpinned wrap or host package is picked up.
///
/// V-105 (confirmed 2026-12-21, PR #74 run 50774081272): the Windows Meson libass build uses
/// `--wrap-mode=nofallback`, `-Dauto_features=disabled`, the native `--pkg-config-path` and the x64
/// `ucrt64` `pkgconf.exe`, and its options build under MSVC. V-132 (confirmed 2026-12-31, CI run
/// 52979423655): the arm64 `clangarm64` `pkgconf.exe` path. V-133 (confirmed 2026-12-31, CI run
/// 52979423655): the Windows arm64 stack builds with clang assembly.
fn meson_stack_steps(archive: &Archive, options: &[String], name: &str, root: &str) -> Vec<Step> {
    let build = below(root, &format!("{BUILD}/{name}"));
    let source = format!(
        "{}{}{}",
        below(root, SRC),
        separator(root),
        archive.folder()
    );
    let install = below(root, INSTALL);
    let pkgconfig = below(root, &format!("{INSTALL}/lib/pkgconfig"));
    let mut setup = vec![
        "setup".to_owned(),
        build.clone(),
        source,
        format!("--prefix={install}"),
        "--buildtype=release".to_owned(),
        "--libdir=lib".to_owned(),
        "-Ddefault_library=shared".to_owned(),
        "--wrap-mode=nofallback".to_owned(),
        format!("--pkg-config-path={pkgconfig}"),
    ];
    setup.extend(options.iter().cloned());
    vec![
        step("meson", &setup),
        step("meson", &["install".to_owned(), "-C".to_owned(), build]),
    ]
}

/// The commands that build and install `FreeType` into the prefix (Windows and macOS only).
#[must_use]
pub fn freetype_steps(pins: &Pins, root: &str) -> Vec<Step> {
    meson_stack_steps(&pins.freetype, &pins.freetype_options, "freetype", root)
}

/// The commands that build and install `HarfBuzz` into the prefix (Windows and macOS only).
///
/// [Verify] V-98: the minimal options build on MSVC and macOS.
#[must_use]
pub fn harfbuzz_steps(pins: &Pins, root: &str) -> Vec<Step> {
    meson_stack_steps(&pins.harfbuzz, &pins.harfbuzz_options, "harfbuzz", root)
}

/// The commands that build and install `FriBidi` into the prefix (Windows and macOS only).
#[must_use]
pub fn fribidi_steps(pins: &Pins, root: &str) -> Vec<Step> {
    meson_stack_steps(&pins.fribidi, &pins.fribidi_options, "fribidi", root)
}

/// Converts a path to its MSYS2 form on Windows; other paths stay as they are.
fn msys_on_windows(os: HostOs, path: String) -> String {
    if os == HostOs::Windows {
        msys_path(&path)
    } else {
        path
    }
}

/// The commands that apply the carried libass patches in the libass source directory.
///
/// The patch path is absolute from the workspace root on every OS. [Verify] V-107: the macOS system
/// `/usr/bin/patch` (Xcode command line tools) and Windows MSYS2 `patch` accept `--forward --batch --fuzz=0`.
#[must_use]
pub fn libass_patch_steps(os: HostOs, pins: &Pins, root: &str, shell: &Shell) -> Vec<Step> {
    let directory = msys_on_windows(os, below(root, &format!("{SRC}/{}", pins.libass.folder())));
    pins.libass_patches
        .iter()
        .map(|patch| {
            let patch_path = msys_on_windows(os, below(root, &patch.path()));
            in_dir(
                shell,
                &directory,
                &[
                    "patch".to_owned(),
                    "-p1".to_owned(),
                    "--forward".to_owned(),
                    "--batch".to_owned(),
                    "--fuzz=0".to_owned(),
                    "-i".to_owned(),
                    patch_path,
                ],
            )
        })
        .collect()
}

fn autotools_libass_steps(
    pins: &Pins,
    root: &str,
    jobs: usize,
    shell: &Shell,
    configure_flags: &[String],
) -> Vec<Step> {
    let source = below(root, &format!("{SRC}/{}", pins.libass.folder()));
    let install = below(root, INSTALL);
    let mut configure = words(&["./configure"]);
    configure.push(format!("--prefix={install}"));
    configure.extend(configure_flags.iter().cloned());
    vec![
        in_dir(shell, &source, &configure),
        in_dir(shell, &source, &["make".to_owned(), format!("-j{jobs}")]),
        in_dir(shell, &source, &words(&["make", "install"])),
    ]
}

/// The commands that build and install libass: Meson with MSVC on Windows, autotools on Linux and macOS.
#[must_use]
pub fn libass_steps(os: HostOs, pins: &Pins, root: &str, jobs: usize, shell: &Shell) -> Vec<Step> {
    let mut steps = libass_patch_steps(os, pins, root, shell);
    match os {
        HostOs::Windows => {
            let build = below(root, &format!("{BUILD}/libass"));
            let source = format!(
                "{}{}{}",
                below(root, SRC),
                separator(root),
                pins.libass.folder()
            );
            let install = below(root, INSTALL);
            let pkgconfig = below(root, &format!("{INSTALL}/lib/pkgconfig"));
            let mut setup = vec![
                "setup".to_owned(),
                build.clone(),
                source,
                format!("--prefix={install}"),
                "--buildtype=release".to_owned(),
                "--libdir=lib".to_owned(),
                "--wrap-mode=nofallback".to_owned(),
                format!("--pkg-config-path={pkgconfig}"),
                "-Ddefault_library=shared".to_owned(),
            ];
            setup.extend(pins.libass_options.iter().cloned());
            steps.push(step("meson", &setup));
            steps.push(step(
                "meson",
                &["install".to_owned(), "-C".to_owned(), build],
            ));
        }
        HostOs::Linux => steps.extend(autotools_libass_steps(
            pins,
            root,
            jobs,
            shell,
            &pins.libass_configure_linux,
        )),
        HostOs::MacOs => {
            let mut configure = pins.libass_configure_macos.clone();
            configure.push("LDFLAGS=-Wl,-rpath,@loader_path".to_owned());
            steps.extend(autotools_libass_steps(pins, root, jobs, shell, &configure));
        }
    }
    steps
}

/// The commands that drop cargo's cached FFmpeg bindings so the next build regenerates them from the new headers.
///
/// A failure is harmless (the package may not be part of the build), so the runner ignores the outcome.
#[must_use]
pub fn clean_bindings_steps() -> Vec<Step> {
    let clean = words(&["clean", "-p", "ffmpeg-sys-next"]);
    let mut coverage = clean.clone();
    coverage.extend(words(&["--target-dir", "target/llvm-cov-target"]));
    vec![step("cargo", &clean), step("cargo", &coverage)]
}

/// The commands that build and install zlib as a static library (Windows only).
#[must_use]
pub fn zlib_steps(pins: &Pins, root: &str) -> Vec<Step> {
    let separator = separator(root);
    let build = below(root, &format!("{BUILD}/zlib"));
    let source = format!("{}{separator}{}", below(root, SRC), pins.zlib.folder());
    let mut configure = words(&["-S"]);
    configure.extend([
        source,
        "-B".to_owned(),
        build.clone(),
        "-G".to_owned(),
        "Ninja".to_owned(),
        "-DCMAKE_BUILD_TYPE=Release".to_owned(),
        format!("-DCMAKE_INSTALL_PREFIX={}", below(root, INSTALL)),
        "-DZLIB_BUILD_SHARED=OFF".to_owned(),
        "-DZLIB_BUILD_TESTING=OFF".to_owned(),
    ]);
    vec![
        step("cmake", &configure),
        step("cmake", &["--build".to_owned(), build.clone()]),
        step("cmake", &["--install".to_owned(), build]),
    ]
}

/// The static library zlib installed: the first `*.lib` in `lib_listing` other than `z.lib`.
#[must_use]
pub fn zlib_static_name(lib_listing: &[String]) -> Option<String> {
    lib_listing
        .iter()
        .find(|name| {
            let is_lib = std::path::Path::new(name.as_str())
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("lib"));
            is_lib && name.as_str() != "z.lib"
        })
        .cloned()
}

/// The commands that configure, build and install FFmpeg.
#[must_use]
pub fn ffmpeg_steps(
    os: HostOs,
    arch: HostArch,
    pins: &Pins,
    root: &str,
    jobs: usize,
    shell: &Shell,
) -> Vec<Step> {
    let source = format!(
        "{}{}{}",
        below(root, SRC),
        separator(root),
        pins.ffmpeg.folder()
    );
    let install = below(root, INSTALL);
    let windows = os == HostOs::Windows;
    let (dir, prefix) = if windows {
        (msys_path(&source), msys_path(&install))
    } else {
        (source, install.clone())
    };
    let mut configure = Vec::new();
    if windows {
        // MSYS2's login profile resets PKG_CONFIG_PATH, so it is set again right here.
        let pkg_config = msys_path(&below(root, &format!("{INSTALL}/lib/pkgconfig")));
        configure.extend(["env".to_owned(), format!("PKG_CONFIG_PATH={pkg_config}")]);
    }
    configure.extend(["./configure".to_owned(), format!("--prefix={prefix}")]);
    configure.extend(pins.configure_for(os, arch));
    if windows {
        // FFmpeg's configure evaluates its arguments, which would eat backslashes.
        let slashed = install.replace('\\', "/");
        configure.push(format!("--extra-cflags=-I{slashed}/include"));
        configure.push(format!("--extra-ldflags=-LIBPATH:{slashed}/lib"));
        // pkgconf avoids other pkg-config wrappers on PATH (a broken one ships with Strawberry Perl).
        configure.push("--pkg-config=pkgconf".to_owned());
    }
    let mut steps = vec![
        in_dir(shell, &dir, &configure),
        in_dir(shell, &dir, &["make".to_owned(), format!("-j{jobs}")]),
        in_dir(shell, &dir, &words(&["make", "install"])),
    ];
    if windows {
        // FFmpeg's MSVC shared build installs the import libraries into bin; ffmpeg-sys-next looks in lib.
        let mut copy = words(&["cp"]);
        copy.extend(
            ["avutil", "avcodec", "avformat"].map(|name| format!("{prefix}/bin/{name}.lib")),
        );
        copy.push(format!("{prefix}/lib"));
        steps.push(in_dir(shell, &dir, &copy));
    }
    steps
}

/// The commands that install the pinned Vulkan headers into the prefix (Linux only).
#[must_use]
pub fn vulkan_headers_steps(pins: &Pins, root: &str) -> Vec<Step> {
    let source = format!("{}/{}", below(root, SRC), pins.vulkan_headers.folder());
    vec![step(
        "cp",
        &[
            "-R".to_owned(),
            format!("{source}/include/vulkan"),
            format!("{source}/include/vk_video"),
            below(root, &format!("{INSTALL}/include")),
        ],
    )]
}

/// The `vulkan.pc` pkg-config file pointing FFmpeg at the pinned Vulkan 1.4 headers (Linux only).
#[must_use]
pub fn vulkan_pc(install_prefix: &str) -> String {
    format!(
        "prefix={install_prefix}\nincludedir=${{prefix}}/include\n\nName: Vulkan-Headers\nDescription: Khronos Vulkan API headers\nVersion: 1.4.341\nCflags: -I${{includedir}}\nLibs:\n"
    )
}

/// What is wrong with the `config_components.h` FFmpeg's configure wrote: one message per problem.
///
/// FFmpeg writes every component define (decoders, demuxers, hwaccels) only to this file, never to `config.h`.
#[must_use]
pub fn component_problems(os: HostOs, config_components_h: &str) -> Vec<String> {
    let mut required = vec![("CONFIG_OPUS_DECODER", "the Opus decoder")];
    if os == HostOs::Linux {
        required.extend([
            ("CONFIG_H264_VULKAN_HWACCEL", "the H.264 Vulkan hwaccel"),
            ("CONFIG_HEVC_VULKAN_HWACCEL", "the HEVC Vulkan hwaccel"),
            ("CONFIG_AV1_VULKAN_HWACCEL", "the AV1 Vulkan hwaccel"),
            ("CONFIG_VP9_VULKAN_HWACCEL", "the VP9 Vulkan hwaccel"),
            ("CONFIG_H264_VAAPI_HWACCEL", "the H.264 VA-API hwaccel"),
            ("CONFIG_HEVC_VAAPI_HWACCEL", "the HEVC VA-API hwaccel"),
            ("CONFIG_AV1_VAAPI_HWACCEL", "the AV1 VA-API hwaccel"),
            ("CONFIG_VP9_VAAPI_HWACCEL", "the VP9 VA-API hwaccel"),
        ]);
    }
    let mut problems = Vec::new();
    for (define, what) in required {
        if !config_components_h.contains(&format!("#define {define} 1")) {
            problems.push(format!(
                "config_components.h lacks {what} ({define} is not 1)"
            ));
        }
    }
    problems
}

/// What is wrong with the `config.h` FFmpeg's configure wrote: one message per problem.
#[must_use]
pub fn config_problems(os: HostOs, config_h: &str) -> Vec<String> {
    let threads = match os {
        HostOs::Windows => "HAVE_W32THREADS",
        HostOs::Linux | HostOs::MacOs => "HAVE_PTHREADS",
    };
    let mut required = vec![
        ("CONFIG_LIBDAV1D", "dav1d support"),
        ("CONFIG_ZLIB", "zlib support"),
        ("CONFIG_SWRESAMPLE", "libswresample"),
        (threads, "thread support"),
    ];
    if os == HostOs::Linux {
        required.extend([
            ("CONFIG_VULKAN", "Vulkan support"),
            ("CONFIG_VULKAN_1_4", "Vulkan 1.4 headers"),
            ("CONFIG_VAAPI", "VA-API support"),
            ("CONFIG_LIBDRM", "libdrm support"),
        ]);
    }
    let mut problems = Vec::new();
    for (define, what) in required {
        if !config_h.contains(&format!("#define {define} 1")) {
            problems.push(format!("config.h lacks {what} ({define} is not 1)"));
        }
    }
    if !config_h.contains(r#"#define FFMPEG_LICENSE "LGPL version 2.1 or later""#) {
        problems.push("config.h does not say LGPL version 2.1 or later".to_owned());
    }
    for (define, what) in [
        ("CONFIG_GPL", "GPL"),
        ("CONFIG_NONFREE", "nonfree"),
        ("CONFIG_VERSION3", "version 3"),
    ] {
        if config_h.contains(&format!("#define {define} 1")) {
            problems.push(format!("config.h enables {what} ({define} is 1)"));
        }
    }
    problems
}

/// The command that prints how the built libavcodec finds its dependencies (none on Windows).
#[must_use]
pub fn link_check(os: HostOs, root: &str) -> Option<Step> {
    let lib = |name: &str| below(root, &format!("{INSTALL}/lib/{name}"));
    match os {
        HostOs::Linux => Some(step("readelf", &["-d".to_owned(), lib("libavcodec.so")])),
        HostOs::MacOs => Some(step("otool", &["-L".to_owned(), lib("libavcodec.dylib")])),
        HostOs::Windows => None,
    }
}

/// The command that lists the load commands of the built library (macOS only), to check its run path.
#[must_use]
pub fn run_path_check(os: HostOs, root: &str, library: &str) -> Option<Step> {
    (os == HostOs::MacOs).then(|| {
        step(
            "otool",
            &[
                "-l".to_owned(),
                below(root, &format!("{INSTALL}/lib/{library}")),
            ],
        )
    })
}

/// What is wrong with the output of the `run_path_check` command, if anything.
///
/// `otool -l` prints each load command as `cmd LC_RPATH` followed by an indented `path <dir> (offset N)` line.
#[must_use]
pub fn run_path_problem(os: HostOs, output: &str, library: &str) -> Option<String> {
    if os != HostOs::MacOs {
        return None;
    }
    let mut in_rpath = false;
    let mut found = false;
    for line in output.lines().map(str::trim) {
        if let Some(command) = line.strip_prefix("cmd ") {
            in_rpath = command == "LC_RPATH";
        } else if in_rpath && let Some(path) = line.strip_prefix("path ") {
            found |= path.split(" (").next() == Some("@loader_path");
        }
    }
    (!found).then(|| format!("{library} has no LC_RPATH of @loader_path"))
}

/// What is wrong with the output of the `link_check` command, if anything.
#[must_use]
pub fn link_problem(os: HostOs, output: &str) -> Option<String> {
    match os {
        HostOs::Linux => {
            let relocatable = output
                .lines()
                .any(|line| line.contains("RUNPATH") && line.contains("[$ORIGIN]"));
            (!relocatable).then(|| "libavcodec.so has no RUNPATH of $ORIGIN".to_owned())
        }
        HostOs::MacOs => macos_link_problem(output, "libavcodec.dylib"),
        HostOs::Windows => None,
    }
}

/// Reads the non-empty lines of `otool -L` output and strips the compatibility-version suffix.
fn otool_dependencies(output: &str) -> Vec<&str> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .skip(1)
        .map(|line| line.split(" (").next().unwrap_or(line))
        .collect()
}

/// Reads `otool -L`: a header line, the library's own install name, then its dependencies.
fn macos_link_problem(output: &str, library_name: &str) -> Option<String> {
    let names = otool_dependencies(output);
    let id = names.first().copied().unwrap_or("");
    if !id.starts_with("@rpath/") {
        return Some(format!(
            "{library_name} install name is not @rpath/...: {id}"
        ));
    }
    names
        .iter()
        .skip(1)
        .find(|name| {
            !(name.starts_with("@rpath/")
                || name.starts_with("/usr/lib/")
                || name.starts_with("/System/"))
        })
        .map(|name| format!("{library_name} references {name} by a path that is not @rpath/..."))
}

/// What is wrong with libass's `config.h` on `os`: one message per missing, wrong or extra provider define.
#[must_use]
pub fn libass_config_problems(os: HostOs, config_h: &str) -> Vec<String> {
    let (required, provider) = font_provider(os);
    let mut problems = Vec::new();
    if !config_h.contains(&format!("#define {required} 1")) {
        problems.push(format!(
            "libass config.h lacks the {provider} font provider ({required} is not 1)"
        ));
    }
    if !config_h.contains("#define CONFIG_ASM 1") {
        problems.push("libass config.h lacks assembly (CONFIG_ASM is not 1)".to_owned());
    }
    for other in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
        let (define, name) = font_provider(other);
        if other != os && config_h.contains(&format!("#define {define} 1")) {
            problems.push(format!(
                "libass config.h enables the {name} font provider on {os:?} ({define} is 1)"
            ));
        }
    }
    problems
}

/// The config define and display name of the font provider libass uses on `os`.
fn font_provider(os: HostOs) -> (&'static str, &'static str) {
    match os {
        HostOs::Linux => ("CONFIG_FONTCONFIG", "fontconfig"),
        HostOs::MacOs => ("CONFIG_CORETEXT", "Core Text"),
        HostOs::Windows => ("CONFIG_DIRECTWRITE", "DirectWrite"),
    }
}

/// The command that prints how the built libass finds its dependencies (none on Windows).
#[must_use]
pub fn libass_link_check(os: HostOs, root: &str, dylib: &str) -> Option<Step> {
    let lib = |name: &str| below(root, &format!("{INSTALL}/lib/{name}"));
    match os {
        HostOs::Linux => Some(step("readelf", &["-d".to_owned(), lib("libass.so")])),
        HostOs::MacOs => Some(step("otool", &["-L".to_owned(), lib(dylib)])),
        HostOs::Windows => None,
    }
}

/// What is wrong with the output of the `libass_link_check` command, if anything.
///
/// Linux requires the shared `FriBidi` and rejects a dependency into the install prefix; it does not require a
/// RUNPATH. macOS requires an `@rpath/libass...` install name and `@rpath/libfribidi...`, with no absolute
/// dependency.
#[must_use]
pub fn libass_link_problem(
    os: HostOs,
    output: &str,
    library_name: &str,
    install_prefix: &str,
) -> Option<String> {
    match os {
        HostOs::Linux => {
            let mut has_fribidi = false;
            for line in output.lines() {
                if line.contains("(NEEDED)") {
                    if line.contains("[libfribidi.so.0]") {
                        has_fribidi = true;
                    }
                    if line.contains(install_prefix) {
                        return Some(format!(
                            "{library_name} links a library from the install prefix: {}",
                            line.trim()
                        ));
                    }
                }
            }
            (!has_fribidi).then(|| {
                format!(
                    "{library_name} does not link the shared FriBidi (no NEEDED entry for libfribidi.so.0)"
                )
            })
        }
        HostOs::MacOs => {
            if let Some(problem) = macos_link_problem(output, library_name) {
                return Some(problem);
            }
            let names = otool_dependencies(output);
            let id = names.first().copied().unwrap_or("");
            if !id.starts_with("@rpath/libass") {
                return Some(format!(
                    "{library_name} install name is not @rpath/libass...: {id}"
                ));
            }
            if !names
                .iter()
                .skip(1)
                .any(|name| name.starts_with("@rpath/libfribidi"))
            {
                return Some(format!(
                    "{library_name} does not link the shared FriBidi (no @rpath/libfribidi... dependency)"
                ));
            }
            None
        }
        HostOs::Windows => None,
    }
}

/// What is wrong with the DLLs libass and `FriBidi` installed in `bin` on Windows: one message per missing DLL.
#[must_use]
pub fn libass_bin_problems(os: HostOs, listing: &[String]) -> Vec<String> {
    if os != HostOs::Windows {
        return Vec::new();
    }
    let has_dll = |needle: &str| {
        listing.iter().any(|name| {
            let lower = name.to_ascii_lowercase();
            lower
                .strip_suffix(".dll")
                .is_some_and(|stem| stem.contains(needle))
        })
    };
    let mut problems = Vec::new();
    if !has_dll("ass") {
        problems.push("libass installed no ass*.dll in bin".to_owned());
    }
    if !has_dll("fribidi") {
        problems.push("FriBidi installed no fribidi*.dll in bin".to_owned());
    }
    problems
}

/// The programs the build needs on `os` and `arch` (MSYS2's are checked separately).
#[must_use]
pub fn required_tools(os: HostOs, arch: HostArch) -> Vec<Tool> {
    let tool = |program, hint| Tool {
        program,
        version_arg: "--version",
        hint,
    };
    let mut tools = match os {
        HostOs::Linux => {
            let apt = "sudo apt install nasm meson ninja-build patch";
            vec![
                tool("curl", "sudo apt install curl"),
                tool("tar", "sudo apt install tar"),
                tool("make", "sudo apt install make"),
                tool("cc", "sudo apt install build-essential"),
                tool("nasm", apt),
                tool("meson", apt),
                tool("ninja", apt),
                tool("patch", apt),
                tool("pkg-config", "sudo apt install pkg-config"),
                tool("readelf", "sudo apt install binutils"),
            ]
        }
        HostOs::MacOs => {
            let brew = "brew install meson ninja pkgconf";
            vec![
                tool("curl", "install the Xcode command line tools"),
                tool("tar", "install the Xcode command line tools"),
                tool("make", "xcode-select --install"),
                tool("cc", "xcode-select --install"),
                tool("meson", brew),
                tool("ninja", brew),
                tool("pkg-config", brew),
                // macOS's system /usr/bin/patch ships with the Xcode command line tools; Homebrew has no formula.
                tool("patch", "xcode-select --install"),
                tool("otool", "xcode-select --install"),
            ]
        }
        HostOs::Windows => {
            let pip = "pip install meson ninja";
            vec![
                tool("curl", "curl ships with Windows 10 and later"),
                Tool {
                    program: "cl",
                    version_arg: "/?",
                    hint: "run from a Developer PowerShell for Visual Studio",
                },
                tool("cmake", "install CMake or Visual Studio's C++ CMake tools"),
                tool("meson", pip),
                tool("ninja", pip),
            ]
        }
    };
    if os == HostOs::Windows && arch == HostArch::Arm64 {
        let llvm = "install LLVM's clang and add it to PATH";
        tools.push(tool("clang", llvm));
        tools.push(tool("clang-cl", llvm));
    }
    tools
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffmpeg::pins::parse_pins;

    fn pins() -> Pins {
        parse_pins(include_str!("../../ffmpeg.toml")).unwrap()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        words(items)
    }

    #[test]
    fn in_dir_keeps_paths_with_spaces_as_one_argument() {
        let step = in_dir(
            &shell(HostOs::Linux, ""),
            "/home/a b/k",
            &strings(&["make"]),
        );
        assert_eq!(step.program, "sh");
        assert_eq!(
            step.args,
            strings(&[
                "-c",
                "cd \"$1\" && shift && exec \"$@\"",
                "sh",
                "/home/a b/k",
                "make"
            ])
        );
        let windows = shell(HostOs::Windows, r"C:\msys64");
        assert_eq!(
            windows,
            Shell {
                program: r"C:\msys64\usr\bin\bash.exe".to_owned(),
                login: true
            }
        );
        let step = in_dir(&windows, "/c/x", &strings(&["make", "install"]));
        assert_eq!(step.program, r"C:\msys64\usr\bin\bash.exe");
        assert_eq!(step.args[0], "-l");
        assert_eq!(step.args[1], "-c");
        assert_eq!(step.args.len(), 7);
        assert!(!shell(HostOs::MacOs, "").login);
    }

    #[test]
    fn msys_path_converts_drive_paths() {
        assert_eq!(msys_path(r"C:\a b\c"), "/c/a b/c");
        assert_eq!(msys_path("d:/x"), "/d/x");
        assert_eq!(msys_path("/usr/bin"), "/usr/bin");
        assert_eq!(msys_path("1:/x"), "1:/x");
        assert_eq!(msys_path(""), "");
        assert_eq!(msys_path("C"), "C");
    }

    #[test]
    fn ffmpeg_steps_configure_with_prefix_and_os_options() {
        let pins = pins();
        let sh = shell(HostOs::Linux, "");
        let steps = ffmpeg_steps(HostOs::Linux, HostArch::X64, &pins, "/ws", 4, &sh);
        assert_eq!(steps.len(), 3);
        let configure = &steps[0];
        assert_eq!(configure.program, "sh");
        assert_eq!(
            configure.args[..4],
            strings(&[
                "-c",
                "cd \"$1\" && shift && exec \"$@\"",
                "sh",
                "/ws/.ffmpeg/src/ffmpeg-9.1"
            ])[..]
        );
        assert_eq!(configure.args[4], "./configure");
        assert_eq!(configure.args[5], "--prefix=/ws/.ffmpeg/install");
        assert!(
            configure
                .args
                .contains(&r"--extra-ldsoflags=-Wl,-rpath,\\\$\$\$\$ORIGIN".to_owned())
        );
        assert_eq!(
            configure.args.len(),
            6 + pins.configure_for(HostOs::Linux, HostArch::X64).len()
        );
        assert_eq!(steps[1].args[4..], strings(&["make", "-j4"])[..]);
        assert_eq!(steps[2].args[4..], strings(&["make", "install"])[..]);

        let sh = shell(HostOs::Windows, r"C:\msys64");
        let steps = ffmpeg_steps(HostOs::Windows, HostArch::X64, &pins, r"C:\ws", 8, &sh);
        let args = &steps[0].args;
        assert_eq!(args[..2], strings(&["-l", "-c"])[..]);
        assert_eq!(args[4], "/c/ws/.ffmpeg/src/ffmpeg-9.1");
        assert_eq!(args[5], "env");
        assert_eq!(
            args[6],
            "PKG_CONFIG_PATH=/c/ws/.ffmpeg/install/lib/pkgconfig"
        );
        assert_eq!(args[7], "./configure");
        assert_eq!(args[8], "--prefix=/c/ws/.ffmpeg/install");
        assert_eq!(args[args.len() - 1], "--pkg-config=pkgconf");
        assert!(args.contains(&"--toolchain=msvc".to_owned()));
        let n = args.len();
        assert_eq!(
            args[n - 3],
            "--extra-cflags=-IC:/ws/.ffmpeg/install/include"
        );
        assert_eq!(
            args[n - 2],
            "--extra-ldflags=-LIBPATH:C:/ws/.ffmpeg/install/lib"
        );
        assert_eq!(steps[1].args[5..], strings(&["make", "-j8"])[..]);
        assert_eq!(steps[2].args[5..], strings(&["make", "install"])[..]);
        // The MSVC shared build installs the import libraries into bin; ffmpeg-sys-next looks in lib.
        assert_eq!(steps.len(), 4);
        assert_eq!(
            steps[3],
            in_dir(
                &sh,
                "/c/ws/.ffmpeg/src/ffmpeg-9.1",
                &strings(&[
                    "cp",
                    "/c/ws/.ffmpeg/install/bin/avutil.lib",
                    "/c/ws/.ffmpeg/install/bin/avcodec.lib",
                    "/c/ws/.ffmpeg/install/bin/avformat.lib",
                    "/c/ws/.ffmpeg/install/lib"
                ])
            )
        );

        let arm64 = ffmpeg_steps(HostOs::Windows, HostArch::Arm64, &pins, r"C:\ws", 8, &sh);
        let args = &arm64[0].args;
        assert!(!steps[0].args.contains(&"--arch=aarch64".to_owned()));
        assert!(!steps[0].args.contains(&"--as=clang".to_owned()));
        let arch_at = args.iter().position(|arg| arg == "--arch=aarch64").unwrap();
        assert_eq!(args[arch_at + 1], "--as=clang");
        let toolchain_at = args
            .iter()
            .position(|arg| arg == "--toolchain=msvc")
            .unwrap();
        assert!(toolchain_at < arch_at);
        assert!(args.contains(&"--enable-w32threads".to_owned()));

        let sh = shell(HostOs::MacOs, "");
        let steps = ffmpeg_steps(HostOs::MacOs, HostArch::Arm64, &pins, "/Users/x", 2, &sh);
        assert!(
            steps[0]
                .args
                .contains(&"--install-name-dir=@rpath".to_owned())
        );
        assert!(
            !steps[0]
                .args
                .iter()
                .any(|a| a.starts_with("--extra-cflags"))
        );
    }

    #[test]
    fn dav1d_steps_set_up_and_install_into_the_prefix() {
        let pins = pins();
        let steps = dav1d_steps(&pins, "/ws");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].program, "meson");
        assert_eq!(
            steps[0].args[..4],
            strings(&[
                "setup",
                "/ws/.ffmpeg/build/dav1d",
                "/ws/.ffmpeg/src/dav1d-1.5.5",
                "--prefix=/ws/.ffmpeg/install"
            ])[..]
        );
        assert_eq!(steps[0].args[4..], pins.dav1d_options[..]);
        assert_eq!(steps[1].program, "meson");
        assert_eq!(
            steps[1].args,
            strings(&["install", "-C", "/ws/.ffmpeg/build/dav1d"])
        );
        let steps = dav1d_steps(&pins, r"C:\ws");
        assert_eq!(steps[0].args[1], r"C:\ws\.ffmpeg\build\dav1d");
        assert_eq!(steps[0].args[2], r"C:\ws\.ffmpeg\src\dav1d-1.5.5");
        assert_eq!(steps[0].args[3], r"--prefix=C:\ws\.ffmpeg\install");
    }

    #[test]
    fn zlib_steps_build_static_with_ninja() {
        let steps = zlib_steps(&pins(), r"C:\ws");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].program, "cmake");
        assert_eq!(
            steps[0].args,
            strings(&[
                "-S",
                r"C:\ws\.ffmpeg\src\zlib-1.4",
                "-B",
                r"C:\ws\.ffmpeg\build\zlib",
                "-G",
                "Ninja",
                "-DCMAKE_BUILD_TYPE=Release",
                r"-DCMAKE_INSTALL_PREFIX=C:\ws\.ffmpeg\install",
                "-DZLIB_BUILD_SHARED=OFF",
                "-DZLIB_BUILD_TESTING=OFF",
            ])
        );
        assert_eq!(steps[1].program, "cmake");
        assert_eq!(
            steps[1].args,
            strings(&["--build", r"C:\ws\.ffmpeg\build\zlib"])
        );
        assert_eq!(steps[2].program, "cmake");
        assert_eq!(
            steps[2].args,
            strings(&["--install", r"C:\ws\.ffmpeg\build\zlib"])
        );
    }

    #[test]
    fn zlib_static_name_skips_z_lib() {
        assert_eq!(
            zlib_static_name(&strings(&["z.lib", "zs.lib"])),
            Some("zs.lib".to_owned())
        );
        assert_eq!(
            zlib_static_name(&strings(&["cmake", "zs.lib"])),
            Some("zs.lib".to_owned())
        );
        assert_eq!(zlib_static_name(&strings(&["z.lib", "zs.dll"])), None);
        assert_eq!(zlib_static_name(&[]), None);
        assert_eq!(
            zlib_static_name(&strings(&["ZS.LIB"])),
            Some("ZS.LIB".to_owned())
        );
    }

    fn good(os: HostOs) -> String {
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
            "#define CONFIG_LIBDAV1D 1\n#define CONFIG_ZLIB 1\n#define CONFIG_SWRESAMPLE 1\n#define {threads} 1\n{linux_hw}#define CONFIG_GPL 0\n#define FFMPEG_LICENSE \"LGPL version 2.1 or later\"\n"
        )
    }

    fn good_components(os: HostOs) -> String {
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

    #[test]
    fn vulkan_headers_steps_copy_both_include_trees_and_pc_exposes_version() {
        let steps = vulkan_headers_steps(&pins(), "/ws");
        assert_eq!(
            steps,
            vec![Step {
                program: "cp".to_owned(),
                args: strings(&[
                    "-R",
                    "/ws/.ffmpeg/src/Vulkan-Headers-vulkan-sdk-1.4.341.0/include/vulkan",
                    "/ws/.ffmpeg/src/Vulkan-Headers-vulkan-sdk-1.4.341.0/include/vk_video",
                    "/ws/.ffmpeg/install/include",
                ]),
            }]
        );
        let pc = vulkan_pc("/ws/.ffmpeg/install");
        assert!(pc.contains("prefix=/ws/.ffmpeg/install\n"));
        assert!(pc.contains("Version: 1.4.341\n"));
        assert!(pc.contains("Cflags: -I${includedir}\n"));
    }

    #[test]
    fn config_problems_accept_a_good_config() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
            assert!(config_problems(os, &good(os)).is_empty(), "{os:?}");
        }
    }

    #[test]
    fn config_problems_require_linux_hw_defines_on_linux_only() {
        for define in [
            "CONFIG_VULKAN",
            "CONFIG_VULKAN_1_4",
            "CONFIG_VAAPI",
            "CONFIG_LIBDRM",
        ] {
            let text = good(HostOs::Linux).replace(
                &format!("#define {define} 1"),
                &format!("#define {define} 0"),
            );
            let problems = config_problems(HostOs::Linux, &text);
            assert_eq!(problems.len(), 1, "{define}");
            assert!(problems[0].contains(define));
        }
        assert!(config_problems(HostOs::MacOs, &good(HostOs::MacOs)).is_empty());
        assert!(config_problems(HostOs::Windows, &good(HostOs::Windows)).is_empty());
    }

    #[test]
    fn config_problems_name_a_missing_dav1d() {
        let text =
            good(HostOs::Linux).replace("#define CONFIG_LIBDAV1D 1", "#define CONFIG_LIBDAV1D 0");
        let problems = config_problems(HostOs::Linux, &text);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("CONFIG_LIBDAV1D"));
    }

    #[test]
    fn config_problems_name_a_missing_zlib() {
        let text = good(HostOs::Linux).replace("#define CONFIG_ZLIB 1", "");
        let problems = config_problems(HostOs::Linux, &text);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("CONFIG_ZLIB"));
    }

    #[test]
    fn config_problems_name_a_missing_swresample() {
        let text = good(HostOs::Linux)
            .replace("#define CONFIG_SWRESAMPLE 1", "#define CONFIG_SWRESAMPLE 0");
        let problems = config_problems(HostOs::Linux, &text);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("CONFIG_SWRESAMPLE"));
        assert!(problems[0].contains("libswresample"));
    }

    #[test]
    fn component_problems_accept_required_components_per_os() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
            assert!(
                component_problems(os, &good_components(os)).is_empty(),
                "{os:?}"
            );
        }
    }

    #[test]
    fn component_problems_name_a_missing_opus_decoder() {
        for text in ["", "#define CONFIG_OPUS_DECODER 0\n"] {
            let problems = component_problems(HostOs::Windows, text);
            assert_eq!(problems.len(), 1);
            assert!(problems[0].contains("CONFIG_OPUS_DECODER"));
            assert!(problems[0].contains("the Opus decoder"));
        }
    }

    #[test]
    fn component_problems_require_linux_hwaccels_on_linux_only() {
        let linux_good = good_components(HostOs::Linux);
        for define in [
            "CONFIG_H264_VULKAN_HWACCEL",
            "CONFIG_HEVC_VULKAN_HWACCEL",
            "CONFIG_AV1_VULKAN_HWACCEL",
            "CONFIG_VP9_VULKAN_HWACCEL",
            "CONFIG_H264_VAAPI_HWACCEL",
            "CONFIG_HEVC_VAAPI_HWACCEL",
            "CONFIG_AV1_VAAPI_HWACCEL",
            "CONFIG_VP9_VAAPI_HWACCEL",
        ] {
            let text = linux_good.replace(
                &format!("#define {define} 1"),
                &format!("#define {define} 0"),
            );
            let problems = component_problems(HostOs::Linux, &text);
            assert_eq!(problems.len(), 1, "{define}");
            assert!(problems[0].contains(define));
        }
        let opus_only = "#define CONFIG_OPUS_DECODER 1\n";
        assert!(component_problems(HostOs::MacOs, opus_only).is_empty());
        assert!(component_problems(HostOs::Windows, opus_only).is_empty());
    }

    #[test]
    fn config_problems_name_missing_threads() {
        let linux = good(HostOs::Linux);
        assert!(config_problems(HostOs::Windows, &linux)[0].contains("HAVE_W32THREADS"));
        assert!(
            config_problems(HostOs::MacOs, &good(HostOs::Windows))[0].contains("HAVE_PTHREADS")
        );
        assert!(
            config_problems(HostOs::Linux, &good(HostOs::Windows))[0].contains("HAVE_PTHREADS")
        );
        assert_eq!(config_problems(HostOs::Windows, &linux).len(), 1);
    }

    #[test]
    fn config_problems_name_a_gpl_build() {
        for define in ["CONFIG_GPL", "CONFIG_NONFREE", "CONFIG_VERSION3"] {
            let text = format!("{}#define {define} 1\n", good(HostOs::Linux));
            let problems = config_problems(HostOs::Linux, &text);
            assert_eq!(problems.len(), 1, "{define}");
            assert!(problems[0].contains(define));
        }
    }

    #[test]
    fn config_problems_name_a_wrong_licence() {
        let text =
            good(HostOs::Linux).replace("LGPL version 2.1 or later", "GPL version 2 or later");
        let problems = config_problems(HostOs::Linux, &text);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("LGPL"));
    }

    #[test]
    fn dylib_name_is_the_versioned_file_not_the_symlink() {
        assert_eq!(
            dylib_name(
                "libdav1d.",
                &strings(&["libdav1d.dylib", "libdav1d.7.dylib", "pkgconfig"])
            ),
            Some("libdav1d.7.dylib".to_owned())
        );
        assert_eq!(
            dylib_name(
                "libdav1d.",
                &strings(&["libdav1d.7.dylib", "libdav1d.dylib"])
            ),
            Some("libdav1d.7.dylib".to_owned())
        );
        assert_eq!(
            dylib_name("libass.", &strings(&["libass.dylib", "libass.9.dylib"])),
            Some("libass.9.dylib".to_owned())
        );
        assert_eq!(
            dylib_name(
                "libfreetype.",
                &strings(&["libfreetype.6.dylib", "libharfbuzz.0.dylib"])
            ),
            Some("libfreetype.6.dylib".to_owned())
        );
        assert_eq!(
            dylib_name("libdav1d.", &strings(&["libdav1d..dylib"])),
            None
        );
        assert_eq!(
            dylib_name("libdav1d.", &strings(&["libdav1d.dylib", "libdav1d.a"])),
            None
        );
        assert_eq!(
            dylib_name("libdav1d.", &strings(&["libother.7.dylib"])),
            None
        );
        assert_eq!(dylib_name("libdav1d.", &[]), None);
    }

    #[test]
    fn install_name_step_sets_an_rpath_id() {
        assert_eq!(
            install_name_step("/ws", "libdav1d.7.dylib"),
            Step {
                program: "install_name_tool".to_owned(),
                args: strings(&[
                    "-id",
                    "@rpath/libdav1d.7.dylib",
                    "/ws/.ffmpeg/install/lib/libdav1d.7.dylib"
                ])
            }
        );
        assert_eq!(
            install_name_step("/ws", "libass.9.dylib"),
            Step {
                program: "install_name_tool".to_owned(),
                args: strings(&[
                    "-id",
                    "@rpath/libass.9.dylib",
                    "/ws/.ffmpeg/install/lib/libass.9.dylib"
                ])
            }
        );
    }

    #[test]
    fn clean_bindings_steps_clean_both_target_folders() {
        let steps = clean_bindings_steps();
        assert_eq!(
            steps,
            vec![
                Step {
                    program: "cargo".to_owned(),
                    args: strings(&["clean", "-p", "ffmpeg-sys-next"])
                },
                Step {
                    program: "cargo".to_owned(),
                    args: strings(&[
                        "clean",
                        "-p",
                        "ffmpeg-sys-next",
                        "--target-dir",
                        "target/llvm-cov-target"
                    ])
                },
            ]
        );
    }

    #[test]
    fn link_check_reads_the_installed_library() {
        assert_eq!(
            link_check(HostOs::Linux, "/ws"),
            Some(Step {
                program: "readelf".to_owned(),
                args: strings(&["-d", "/ws/.ffmpeg/install/lib/libavcodec.so"])
            })
        );
        assert_eq!(
            link_check(HostOs::MacOs, "/ws"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-L", "/ws/.ffmpeg/install/lib/libavcodec.dylib"])
            })
        );
        assert_eq!(link_check(HostOs::Windows, r"C:\ws"), None);
    }

    #[test]
    fn link_problem_reads_readelf_and_otool() {
        let ok = " 0x000000000000001d (RUNPATH)            Library runpath: [$ORIGIN]";
        assert_eq!(link_problem(HostOs::Linux, ok), None);
        let bad = " 0x000000000000001d (RUNPATH)            Library runpath: [/usr/lib]";
        assert!(link_problem(HostOs::Linux, bad).is_some());
        assert!(link_problem(HostOs::Linux, " (RPATH) Library rpath: [$ORIGIN]").is_some());
        assert!(link_problem(HostOs::Linux, "[$ORIGIN]").is_some());
        assert!(link_problem(HostOs::Linux, "").is_some());
        assert_eq!(
            link_problem(
                HostOs::MacOs,
                "libavcodec.dylib:\n@rpath/libavcodec.62.dylib\n"
            ),
            None
        );
        let problem = link_problem(
            HostOs::MacOs,
            "libavcodec.dylib:\n/usr/local/lib/libavcodec.62.dylib\n",
        );
        assert!(
            problem
                .unwrap()
                .contains("/usr/local/lib/libavcodec.62.dylib")
        );
        assert!(link_problem(HostOs::MacOs, "").is_some());
        assert_eq!(link_problem(HostOs::Windows, "anything"), None);
    }

    const OTOOL_L_OK: &str = "libavcodec.dylib:
Load command 0
      cmd LC_SEGMENT_64
  cmdsize 72
Load command 14
          cmd LC_RPATH
      cmdsize 32
         path @loader_path (offset 12)
Load command 15
          cmd LC_FUNCTION_STARTS
      cmdsize 16
";

    #[test]
    fn run_path_check_reads_the_load_commands_on_macos_only() {
        assert_eq!(
            run_path_check(HostOs::MacOs, "/ws", "libavcodec.dylib"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-l", "/ws/.ffmpeg/install/lib/libavcodec.dylib"])
            })
        );
        assert_eq!(
            run_path_check(HostOs::MacOs, "/ws", "libass.dylib"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-l", "/ws/.ffmpeg/install/lib/libass.dylib"])
            })
        );
        assert_eq!(
            run_path_check(HostOs::Linux, "/ws", "libavcodec.dylib"),
            None
        );
        assert_eq!(
            run_path_check(HostOs::Windows, r"C:\ws", "libavcodec.dylib"),
            None
        );
    }

    #[test]
    fn run_path_problem_requires_a_loader_path_rpath() {
        assert_eq!(
            run_path_problem(HostOs::MacOs, OTOOL_L_OK, "libavcodec.dylib"),
            None
        );
        assert_eq!(
            run_path_problem(HostOs::MacOs, OTOOL_L_OK, "libass.dylib"),
            None
        );
        let other = OTOOL_L_OK.replace("@loader_path", "/Users/runner/lib");
        assert!(
            run_path_problem(HostOs::MacOs, &other, "libavcodec.dylib")
                .unwrap()
                .contains("@loader_path")
        );
        assert!(
            run_path_problem(HostOs::MacOs, &other, "libass.dylib")
                .unwrap()
                .contains("libass.dylib")
        );
        assert!(run_path_problem(HostOs::MacOs, "", "libavcodec.dylib").is_some());
        assert!(
            run_path_problem(HostOs::MacOs, "", "libass.dylib")
                .unwrap()
                .contains("libass.dylib")
        );
        // An install name that merely contains the text is not an LC_RPATH.
        let lookalike =
            "Load command 3\n          cmd LC_ID_DYLIB\n         name @loader_path (offset 24)\n";
        assert!(run_path_problem(HostOs::MacOs, lookalike, "libavcodec.dylib").is_some());
        // A path line after a different command does not count.
        let stray = "Load command 3\n          cmd LC_RPATH\n      cmdsize 32\n         path /x (offset 12)\nLoad command 4\n          cmd LC_ID_DYLIB\n         path @loader_path (offset 12)\n";
        assert!(run_path_problem(HostOs::MacOs, stray, "libavcodec.dylib").is_some());
        assert_eq!(
            run_path_problem(HostOs::Linux, "", "libavcodec.dylib"),
            None
        );
        assert_eq!(
            run_path_problem(HostOs::Windows, "", "libavcodec.dylib"),
            None
        );
    }

    #[test]
    fn link_problem_checks_every_macos_dependency() {
        let listing = |dependencies: &str| {
            format!(
                "/ws/.ffmpeg/install/lib/libavcodec.dylib:\n\t@rpath/libavcodec.62.dylib (compatibility version 62.0.0)\n{dependencies}"
            )
        };
        let good = listing(
            "\t@rpath/libdav1d.7.dylib (compatibility version 7.0.0)\n\t@rpath/libavutil.60.dylib (compatibility version 60.0.0)\n\t/usr/lib/libz.1.dylib (compatibility version 1.0.0)\n\t/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation (compatibility version 150.0.0)\n",
        );
        assert_eq!(link_problem(HostOs::MacOs, &good), None);
        let bad = listing(
            "\t/Users/runner/ws/.ffmpeg/install/lib/libdav1d.7.dylib (compatibility version 7.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n",
        );
        let problem = link_problem(HostOs::MacOs, &bad).unwrap();
        assert!(problem.contains("/Users/runner/ws/.ffmpeg/install/lib/libdav1d.7.dylib"));
        assert!(problem.contains("not @rpath/"));
        let relative = listing("\tlibdav1d.7.dylib (compatibility version 7.0.0)\n");
        assert!(link_problem(HostOs::MacOs, &relative).is_some());
        let system_lookalike =
            listing("\t/usrlocal/lib/libx.dylib (compatibility version 1.0.0)\n");
        assert!(link_problem(HostOs::MacOs, &system_lookalike).is_some());
    }

    #[test]
    fn required_tools_differ_per_os() {
        let names = |os| {
            required_tools(os, HostArch::X64)
                .iter()
                .map(|t| t.program)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(HostOs::Linux),
            [
                "curl",
                "tar",
                "make",
                "cc",
                "nasm",
                "meson",
                "ninja",
                "patch",
                "pkg-config",
                "readelf"
            ]
        );
        assert_eq!(
            names(HostOs::MacOs),
            [
                "curl",
                "tar",
                "make",
                "cc",
                "meson",
                "ninja",
                "pkg-config",
                "patch",
                "otool"
            ]
        );
        assert_eq!(
            names(HostOs::Windows),
            ["curl", "cl", "cmake", "meson", "ninja"]
        );
        let linux = required_tools(HostOs::Linux, HostArch::X64);
        assert!(linux.iter().all(|t| t.version_arg == "--version"));
        assert!(
            linux
                .iter()
                .any(|t| t.hint.contains("nasm meson ninja-build"))
        );
        let macos = required_tools(HostOs::MacOs, HostArch::X64);
        assert!(
            macos
                .iter()
                .any(|t| t.hint == "brew install meson ninja pkgconf")
        );
        assert_eq!(macos.last().unwrap().program, "otool");
        assert!(macos.iter().all(|t| t.version_arg == "--version"));
        let windows = required_tools(HostOs::Windows, HostArch::X64);
        assert!(windows[1].hint.contains("Developer PowerShell"));
        assert_eq!(windows[1].version_arg, "/?");
        assert!(windows.iter().any(|t| t.hint == "pip install meson ninja"));
    }

    #[test]
    fn required_tools_include_patch() {
        let linux = required_tools(HostOs::Linux, HostArch::X64);
        let patch = linux.iter().find(|t| t.program == "patch").unwrap();
        assert_eq!(patch.hint, "sudo apt install nasm meson ninja-build patch");
        for name in ["nasm", "meson", "ninja"] {
            let tool = linux.iter().find(|t| t.program == name).unwrap();
            assert!(tool.hint.contains("patch"), "{name}");
        }
        let macos = required_tools(HostOs::MacOs, HostArch::X64);
        let patch = macos.iter().find(|t| t.program == "patch").unwrap();
        assert_eq!(patch.hint, "xcode-select --install");
        assert!(macos.iter().all(|t| t.program != "nasm"));
        for name in ["meson", "ninja", "pkg-config"] {
            let tool = macos.iter().find(|t| t.program == name).unwrap();
            assert_eq!(tool.hint, "brew install meson ninja pkgconf");
        }
        assert!(macos.iter().all(|t| !t.hint.contains("brew install patch")));
        assert!(WINDOWS_MSYS_PROGRAMS.contains(&"make"));
        assert!(WINDOWS_MSYS_PROGRAMS.contains(&"nasm"));
        assert!(WINDOWS_MSYS_PROGRAMS.contains(&"patch"));
        assert!(WINDOWS_MSYS_PROGRAMS.contains(&"pkgconf"));
        assert_eq!(
            windows_pkgconf_hint(HostArch::X64),
            "pacman -S mingw-w64-ucrt-x86_64-pkgconf"
        );
        assert_eq!(
            windows_pkgconf_path(HostArch::X64, r"C:\msys64"),
            r"C:\msys64\ucrt64\bin\pkgconf.exe"
        );
        assert_eq!(
            windows_pkgconf_hint(HostArch::Arm64),
            "pacman -S mingw-w64-clang-aarch64-pkgconf"
        );
        assert_eq!(
            windows_pkgconf_path(HostArch::Arm64, r"D:\msys"),
            r"D:\msys\clangarm64\bin\pkgconf.exe"
        );
        assert_eq!(dav1d_cc(HostOs::Windows, HostArch::Arm64), Some("clang-cl"));
        for (os, arch) in [
            (HostOs::Windows, HostArch::X64),
            (HostOs::Linux, HostArch::X64),
            (HostOs::Linux, HostArch::Arm64),
            (HostOs::MacOs, HostArch::Arm64),
        ] {
            assert_eq!(dav1d_cc(os, arch), None, "{os:?} {arch:?}");
        }
        let windows_arm64 = required_tools(HostOs::Windows, HostArch::Arm64);
        let names: Vec<&str> = windows_arm64.iter().map(|t| t.program).collect();
        assert_eq!(
            names,
            ["curl", "cl", "cmake", "meson", "ninja", "clang", "clang-cl"]
        );
        for tool in &windows_arm64[5..] {
            assert_eq!(tool.version_arg, "--version");
            assert_eq!(tool.hint, "install LLVM's clang and add it to PATH");
        }
        assert_eq!(
            required_tools(HostOs::Windows, HostArch::X64)[..],
            windows_arm64[..5]
        );
    }

    fn tail(step: &Step, count: usize) -> Vec<String> {
        step.args[step.args.len() - count..].to_vec()
    }

    fn libass_good_config(os: HostOs) -> String {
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

    #[test]
    fn linux_builds_only_libass_against_system_libraries() {
        let pins = pins();
        let sh = shell(HostOs::Linux, "");
        let steps = libass_steps(HostOs::Linux, &pins, "/ws", 7, &sh);
        assert_eq!(steps.len(), 8);
        assert!(steps.iter().all(|step| step.program == "sh"));
        assert!(steps.iter().all(|step| step.program != "meson"));
        for step in &steps {
            assert!(
                step.args
                    .contains(&"/ws/.ffmpeg/src/libass-0.17.5".to_owned())
            );
        }
        let configure = &steps[5].args;
        for flag in [
            "./configure",
            "--prefix=/ws/.ffmpeg/install",
            "--enable-fontconfig",
            "--disable-coretext",
            "--disable-directwrite",
            "--enable-asm",
        ] {
            assert!(configure.contains(&flag.to_owned()), "{flag}");
        }
        assert_eq!(steps[6].args[4..], strings(&["make", "-j7"])[..]);
        assert_eq!(steps[7].args[4..], strings(&["make", "install"])[..]);
    }

    #[test]
    fn windows_builds_the_stack_with_meson_msvc() {
        let pins = pins();
        let root = r"C:\ws";
        let sh = shell(HostOs::Windows, r"C:\msys64");
        let mut plan = freetype_steps(&pins, root);
        plan.extend(harfbuzz_steps(&pins, root));
        plan.extend(fribidi_steps(&pins, root));
        plan.extend(libass_steps(HostOs::Windows, &pins, root, 4, &sh));
        let setups: Vec<&Step> = plan
            .iter()
            .filter(|step| {
                step.program == "meson" && step.args.first().map(String::as_str) == Some("setup")
            })
            .collect();
        assert_eq!(
            setups
                .iter()
                .map(|step| step.args[1].as_str())
                .collect::<Vec<_>>(),
            [
                r"C:\ws\.ffmpeg\build\freetype",
                r"C:\ws\.ffmpeg\build\harfbuzz",
                r"C:\ws\.ffmpeg\build\fribidi",
                r"C:\ws\.ffmpeg\build\libass",
            ]
        );
        for setup in &setups {
            for flag in [
                "--buildtype=release",
                "--libdir=lib",
                "-Ddefault_library=shared",
                r"--prefix=C:\ws\.ffmpeg\install",
                "--wrap-mode=nofallback",
                r"--pkg-config-path=C:\ws\.ffmpeg\install\lib\pkgconfig",
                "-Dauto_features=disabled",
            ] {
                assert!(setup.args.contains(&flag.to_owned()), "{flag}");
            }
        }
        assert!(setups[0].args.contains(&"-Dharfbuzz=disabled".to_owned()));
        assert!(setups[1].args.contains(&"-Dgpu_demo=disabled".to_owned()));
        assert!(setups[2].args.contains(&"-Ddocs=false".to_owned()));
        let libass = setups[3];
        for flag in [
            "-Ddirectwrite=enabled",
            "-Dfontconfig=disabled",
            "-Dasm=enabled",
            "-Dtest=disabled",
        ] {
            assert!(libass.args.contains(&flag.to_owned()), "{flag}");
        }
        let install = |build: &str| {
            plan.iter()
                .position(|step| {
                    step.program == "meson"
                        && step.args.first().map(String::as_str) == Some("install")
                        && step.args.iter().any(|arg| arg == build)
                })
                .unwrap()
        };
        let freetype_install = install(r"C:\ws\.ffmpeg\build\freetype");
        let harfbuzz_setup = plan
            .iter()
            .position(|step| {
                step.program == "meson"
                    && step.args.first().map(String::as_str) == Some("setup")
                    && step.args.get(1).map(String::as_str) == Some(r"C:\ws\.ffmpeg\build\harfbuzz")
            })
            .unwrap();
        let harfbuzz_install = install(r"C:\ws\.ffmpeg\build\harfbuzz");
        let fribidi_setup = plan
            .iter()
            .position(|step| {
                step.program == "meson"
                    && step.args.first().map(String::as_str) == Some("setup")
                    && step.args.get(1).map(String::as_str) == Some(r"C:\ws\.ffmpeg\build\fribidi")
            })
            .unwrap();
        let fribidi_install = install(r"C:\ws\.ffmpeg\build\fribidi");
        let first_patch = plan
            .iter()
            .position(|step| step.args.contains(&"patch".to_owned()))
            .unwrap();
        let libass_setup = plan
            .iter()
            .position(|step| {
                step.program == "meson"
                    && step.args.first().map(String::as_str) == Some("setup")
                    && step.args.get(1).map(String::as_str) == Some(r"C:\ws\.ffmpeg\build\libass")
            })
            .unwrap();
        assert!(freetype_install < harfbuzz_setup);
        assert!(harfbuzz_install < fribidi_setup);
        assert!(fribidi_install < first_patch);
        assert!(first_patch < libass_setup);
    }

    #[test]
    fn macos_builds_libass_with_autotools_coretext() {
        let pins = pins();
        let sh = shell(HostOs::MacOs, "");
        for steps in [
            freetype_steps(&pins, "/ws"),
            harfbuzz_steps(&pins, "/ws"),
            fribidi_steps(&pins, "/ws"),
        ] {
            let setup = &steps[0];
            assert_eq!(setup.program, "meson");
            assert_eq!(setup.args[0], "setup");
            for flag in [
                "--wrap-mode=nofallback",
                "-Dauto_features=disabled",
                "--pkg-config-path=/ws/.ffmpeg/install/lib/pkgconfig",
                "--buildtype=release",
                "--libdir=lib",
                "-Ddefault_library=shared",
                "--prefix=/ws/.ffmpeg/install",
            ] {
                assert!(setup.args.contains(&flag.to_owned()), "{flag}");
            }
        }
        let steps = libass_steps(HostOs::MacOs, &pins, "/ws", 5, &sh);
        assert_eq!(steps.len(), 8);
        assert!(steps.iter().all(|step| step.program == "sh"));
        let configure = &steps[5].args;
        let configure_start = configure
            .iter()
            .position(|arg| arg == "./configure")
            .unwrap();
        let mut expected = strings(&["./configure", "--prefix=/ws/.ffmpeg/install"]);
        expected.extend(pins.libass_configure_macos.iter().cloned());
        expected.push("LDFLAGS=-Wl,-rpath,@loader_path".to_owned());
        assert_eq!(&configure[configure_start..], expected.as_slice());
        assert!(!configure.contains(&"env".to_owned()));
        for flag in [
            "--enable-coretext",
            "--disable-fontconfig",
            "--enable-shared",
            "--disable-static",
            "--enable-asm",
        ] {
            assert!(configure.contains(&flag.to_owned()), "{flag}");
        }
        assert_eq!(steps[6].args[4..], strings(&["make", "-j5"])[..]);
        assert_eq!(steps[7].args[4..], strings(&["make", "install"])[..]);
        assert_eq!(
            install_name_step("/ws", "libass.9.dylib"),
            Step {
                program: "install_name_tool".to_owned(),
                args: strings(&[
                    "-id",
                    "@rpath/libass.9.dylib",
                    "/ws/.ffmpeg/install/lib/libass.9.dylib"
                ])
            }
        );
        assert_eq!(
            dylib_name("libass.", &strings(&["libass.dylib", "libass.9.dylib"])),
            Some("libass.9.dylib".to_owned())
        );
        assert_eq!(
            run_path_check(HostOs::MacOs, "/ws", "libass.dylib"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-l", "/ws/.ffmpeg/install/lib/libass.dylib"])
            })
        );
        assert!(
            run_path_problem(HostOs::MacOs, "", "libass.dylib")
                .unwrap()
                .contains("libass.dylib")
        );
    }

    #[test]
    fn libass_patch_steps_use_patch_flags() {
        let pins = pins();
        let linux = shell(HostOs::Linux, "");
        let steps = libass_patch_steps(HostOs::Linux, &pins, "/ws", &linux);
        assert_eq!(steps.len(), pins.libass_patches.len());
        assert_eq!(steps.len(), 5);
        for (step, patch) in steps.iter().zip(&pins.libass_patches) {
            assert_eq!(step.program, "sh");
            assert!(
                step.args
                    .contains(&"/ws/.ffmpeg/src/libass-0.17.5".to_owned())
            );
            let patch_path = format!("/ws/xtask/patches/libass/{}.patch", patch.name);
            let expected = strings(&[
                "patch",
                "-p1",
                "--forward",
                "--batch",
                "--fuzz=0",
                "-i",
                &patch_path,
            ]);
            assert_eq!(tail(step, expected.len()), expected);
        }
        let mac = shell(HostOs::MacOs, "");
        let steps = libass_patch_steps(HostOs::MacOs, &pins, "/ws", &mac);
        let patch_path = format!(
            "/ws/xtask/patches/libass/{}.patch",
            pins.libass_patches[0].name
        );
        assert_eq!(
            tail(&steps[0], 7),
            strings(&[
                "patch",
                "-p1",
                "--forward",
                "--batch",
                "--fuzz=0",
                "-i",
                &patch_path,
            ])
        );
        let windows = shell(HostOs::Windows, r"C:\msys64");
        let steps = libass_patch_steps(HostOs::Windows, &pins, r"C:\ws", &windows);
        assert_eq!(steps.len(), 5);
        for (step, patch) in steps.iter().zip(&pins.libass_patches) {
            assert_eq!(step.program, r"C:\msys64\usr\bin\bash.exe");
            assert!(
                step.args
                    .contains(&"/c/ws/.ffmpeg/src/libass-0.17.5".to_owned())
            );
            let patch_path = format!("/c/ws/xtask/patches/libass/{}.patch", patch.name);
            let expected = strings(&[
                "patch",
                "-p1",
                "--forward",
                "--batch",
                "--fuzz=0",
                "-i",
                &patch_path,
            ]);
            assert_eq!(tail(step, expected.len()), expected);
        }
    }

    #[test]
    fn libass_config_problems_require_the_os_provider() {
        for os in [HostOs::Linux, HostOs::MacOs, HostOs::Windows] {
            let good = libass_good_config(os);
            assert!(libass_config_problems(os, &good).is_empty(), "{os:?}");
            let (define, provider) = match os {
                HostOs::Linux => ("CONFIG_FONTCONFIG", "fontconfig"),
                HostOs::MacOs => ("CONFIG_CORETEXT", "Core Text"),
                HostOs::Windows => ("CONFIG_DIRECTWRITE", "DirectWrite"),
            };
            let wrong = good.replace(
                &format!("#define {define} 1"),
                &format!("#define {define} 0"),
            );
            let problems = libass_config_problems(os, &wrong);
            assert_eq!(problems.len(), 1, "{os:?}");
            assert!(problems[0].contains(define));
            assert!(problems[0].contains(provider));
            let missing = good.replace(&format!("#define {define} 1\n"), "");
            let problems = libass_config_problems(os, &missing);
            assert_eq!(problems.len(), 1, "{os:?}");
            assert!(problems[0].contains(define));
            assert!(problems[0].contains(provider));
            let no_asm = good.replace("#define CONFIG_ASM 1", "#define CONFIG_ASM 0");
            let problems = libass_config_problems(os, &no_asm);
            assert_eq!(problems.len(), 1, "{os:?}");
            assert!(problems[0].contains("CONFIG_ASM"));
            for (other_define, other_os) in [
                ("CONFIG_FONTCONFIG", HostOs::Linux),
                ("CONFIG_CORETEXT", HostOs::MacOs),
                ("CONFIG_DIRECTWRITE", HostOs::Windows),
            ] {
                if other_os == os {
                    continue;
                }
                let enabled = good.replace(
                    &format!("#define {other_define} 0"),
                    &format!("#define {other_define} 1"),
                );
                let problems = libass_config_problems(os, &enabled);
                assert_eq!(problems.len(), 1, "{os:?} {other_define}");
                assert!(problems[0].contains(other_define));
            }
        }
    }

    #[test]
    fn libass_link_problem_requires_shared_fribidi() {
        let linux_good = " 0x0000000000000001 (NEEDED) Shared library: [libfribidi.so.0]\n 0x0000000000000002 (NEEDED) Shared library: [libfreetype.so.6]\n 0x0000000000000003 (NEEDED) Shared library: [libm.so.6]\n";
        assert_eq!(
            libass_link_problem(
                HostOs::Linux,
                linux_good,
                "libass.so",
                "/ws/.ffmpeg/install"
            ),
            None
        );
        for bad in [
            " 0x0000000000000001 (NEEDED) Shared library: [libfribidi.so]\n",
            " 0x0000000000000001 (SONAME) Library soname: [libfribidi.so.0]\n",
            "",
        ] {
            let problem =
                libass_link_problem(HostOs::Linux, bad, "libass.so", "/ws/.ffmpeg/install")
                    .unwrap();
            assert!(problem.contains("libass.so"));
            assert!(problem.contains("libfribidi.so.0"));
        }
        let prefixed = " 0x0000000000000001 (NEEDED) Shared library: [libfribidi.so.0]\n 0x0000000000000002 (NEEDED) Shared library: [/ws/.ffmpeg/install/lib/libfreetype.so.6]\n";
        let problem =
            libass_link_problem(HostOs::Linux, prefixed, "libass.so", "/ws/.ffmpeg/install")
                .unwrap();
        assert!(problem.contains("/ws/.ffmpeg/install/lib/libfreetype.so.6"));

        let mac_good = "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n\t@rpath/libfribidi.0.dylib (compatibility version 0.0.0)\n\t/usr/lib/libSystem.B.dylib (compatibility version 1.0.0)\n";
        assert_eq!(
            libass_link_problem(
                HostOs::MacOs,
                mac_good,
                "libass.dylib",
                "/ws/.ffmpeg/install"
            ),
            None
        );
        let mac_absolute = "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n\t/ws/.ffmpeg/install/lib/libfribidi.0.dylib (compatibility version 0.0.0)\n";
        let problem = libass_link_problem(
            HostOs::MacOs,
            mac_absolute,
            "libass.dylib",
            "/ws/.ffmpeg/install",
        )
        .unwrap();
        assert!(problem.contains("/ws/.ffmpeg/install/lib/libfribidi.0.dylib"));
        let mac_no_fribidi = "libass.9.dylib:\n\t@rpath/libass.9.dylib (compatibility version 9.0.0)\n\t@rpath/libavutil.60.dylib (compatibility version 60.0.0)\n";
        let problem = libass_link_problem(
            HostOs::MacOs,
            mac_no_fribidi,
            "libass.dylib",
            "/ws/.ffmpeg/install",
        )
        .unwrap();
        assert!(problem.contains("libass.dylib"));
        assert!(problem.contains("libfribidi"));
        let mac_wrong_id = "libother.9.dylib:\n\t@rpath/libother.9.dylib (compatibility version 9.0.0)\n\t@rpath/libfribidi.0.dylib (compatibility version 0.0.0)\n";
        let problem = libass_link_problem(
            HostOs::MacOs,
            mac_wrong_id,
            "libass.dylib",
            "/ws/.ffmpeg/install",
        )
        .unwrap();
        assert!(problem.contains("@rpath/libass"));
        assert_eq!(
            libass_link_problem(HostOs::Windows, "anything", "libass.dll", "/ws"),
            None
        );

        assert!(
            libass_bin_problems(HostOs::Windows, &strings(&["ass-9.dll", "fribidi-0.dll"]))
                .is_empty()
        );
        let missing_fribidi = libass_bin_problems(HostOs::Windows, &strings(&["ass-9.dll"]));
        assert_eq!(missing_fribidi.len(), 1);
        assert!(missing_fribidi[0].contains("fribidi"));
    }

    #[test]
    fn libass_bin_problems_checks_the_windows_dll_names() {
        assert!(
            libass_bin_problems(HostOs::Windows, &strings(&["ASS-9.DLL", "FRIBIDI-0.DLL"]))
                .is_empty()
        );
        let missing_ass = libass_bin_problems(HostOs::Windows, &strings(&["fribidi-0.dll"]));
        assert_eq!(missing_ass.len(), 1);
        assert!(missing_ass[0].contains("ass"));
        let both = libass_bin_problems(HostOs::Windows, &strings(&["ass-9.lib", "readme.txt"]));
        assert_eq!(both.len(), 2);
        assert!(both.iter().any(|problem| problem.contains("ass")));
        assert!(both.iter().any(|problem| problem.contains("fribidi")));
        for os in [HostOs::Linux, HostOs::MacOs] {
            assert!(libass_bin_problems(os, &strings(&["ass-9.dll"])).is_empty());
        }
    }

    #[test]
    fn libass_link_check_reads_the_installed_library() {
        assert_eq!(
            libass_link_check(HostOs::Linux, "/ws", ""),
            Some(Step {
                program: "readelf".to_owned(),
                args: strings(&["-d", "/ws/.ffmpeg/install/lib/libass.so"])
            })
        );
        assert_eq!(
            libass_link_check(HostOs::MacOs, "/ws", "libass.9.dylib"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-L", "/ws/.ffmpeg/install/lib/libass.9.dylib"])
            })
        );
        assert_eq!(
            libass_link_check(HostOs::Windows, r"C:\ws", "libass.dll"),
            None
        );
    }

    #[test]
    fn macos_link_problem_names_the_library() {
        let bad = "libass.dylib:\n/usr/local/lib/libass.9.dylib\n";
        let problem = macos_link_problem(bad, "libass.dylib").unwrap();
        assert!(problem.contains("libass.dylib"));
        assert!(problem.contains("/usr/local/lib/libass.9.dylib"));
        let problem = macos_link_problem("", "libass.dylib").unwrap();
        assert!(problem.contains("libass.dylib"));
    }

    #[test]
    fn constants_are_the_ffmpeg_folders() {
        assert_eq!(DOWNLOADS, ".ffmpeg/downloads");
        assert_eq!(SRC, ".ffmpeg/src");
        assert_eq!(BUILD, ".ffmpeg/build");
        assert_eq!(INSTALL, ".ffmpeg/install");
        assert_eq!(STAMP, ".ffmpeg/install/koma-ffmpeg.stamp");
    }
}
