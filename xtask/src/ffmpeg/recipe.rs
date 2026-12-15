//! The build recipe: the commands, checks and tool lists of the FFmpeg build, as pure functions.

use super::pins::Pins;
use crate::tools::HostOs;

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

/// The versioned dylib dav1d installed (`libdav1d.7.dylib`), not the `libdav1d.dylib` symlink.
#[must_use]
pub fn dav1d_dylib_name(lib_listing: &[String]) -> Option<String> {
    lib_listing
        .iter()
        .find(|name| {
            // `libdav1d.dylib` has no version between the dots, so it does not match.
            name.strip_prefix("libdav1d.")
                .and_then(|rest| rest.strip_suffix(".dylib"))
                .is_some_and(|version| !version.is_empty())
        })
        .cloned()
}

/// The command that gives the installed dylib `name` an `@rpath` install name (macOS only).
///
/// Meson's install step rewrites the id of every dylib to its absolute path, which FFmpeg would then record.
#[must_use]
pub fn dav1d_install_name_step(root: &str, name: &str) -> Step {
    step(
        "install_name_tool",
        &[
            "-id".to_owned(),
            format!("@rpath/{name}"),
            below(root, &format!("{INSTALL}/lib/{name}")),
        ],
    )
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
pub fn ffmpeg_steps(os: HostOs, pins: &Pins, root: &str, jobs: usize, shell: &Shell) -> Vec<Step> {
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
    configure.extend(pins.configure_for(os));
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

/// The command that lists the load commands of the built libavcodec (macOS only), to check its run path.
#[must_use]
pub fn run_path_check(os: HostOs, root: &str) -> Option<Step> {
    (os == HostOs::MacOs).then(|| {
        step(
            "otool",
            &[
                "-l".to_owned(),
                below(root, &format!("{INSTALL}/lib/libavcodec.dylib")),
            ],
        )
    })
}

/// What is wrong with the output of the `run_path_check` command, if anything.
///
/// `otool -l` prints each load command as `cmd LC_RPATH` followed by an indented `path <dir> (offset N)` line.
#[must_use]
pub fn run_path_problem(os: HostOs, output: &str) -> Option<String> {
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
    (!found).then(|| "libavcodec.dylib has no LC_RPATH of @loader_path".to_owned())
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
        HostOs::MacOs => macos_link_problem(output),
        HostOs::Windows => None,
    }
}

/// Reads `otool -L`: a header line, the library's own install name, then its dependencies.
fn macos_link_problem(output: &str) -> Option<String> {
    let mut names = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .skip(1)
        .map(|line| line.split(" (").next().unwrap_or(line));
    let id = names.next().unwrap_or("");
    if !id.starts_with("@rpath/") {
        return Some(format!(
            "libavcodec.dylib install name is not @rpath/...: {id}"
        ));
    }
    names
        .find(|name| {
            !(name.starts_with("@rpath/")
                || name.starts_with("/usr/lib/")
                || name.starts_with("/System/"))
        })
        .map(|name| format!("libavcodec.dylib references {name} by a path that is not @rpath/..."))
}

/// The programs the build needs on `os` (MSYS2's are checked separately).
#[must_use]
pub fn required_tools(os: HostOs) -> Vec<Tool> {
    let tool = |program, hint| Tool {
        program,
        version_arg: "--version",
        hint,
    };
    match os {
        HostOs::Linux => {
            let apt = "sudo apt install nasm meson ninja-build";
            vec![
                tool("curl", "sudo apt install curl"),
                tool("tar", "sudo apt install tar"),
                tool("make", "sudo apt install make"),
                tool("cc", "sudo apt install build-essential"),
                tool("nasm", apt),
                tool("meson", apt),
                tool("ninja", apt),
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
    }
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
        let steps = ffmpeg_steps(HostOs::Linux, &pins, "/ws", 4, &sh);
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
            6 + pins.configure_for(HostOs::Linux).len()
        );
        assert_eq!(steps[1].args[4..], strings(&["make", "-j4"])[..]);
        assert_eq!(steps[2].args[4..], strings(&["make", "install"])[..]);

        let sh = shell(HostOs::Windows, r"C:\msys64");
        let steps = ffmpeg_steps(HostOs::Windows, &pins, r"C:\ws", 8, &sh);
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

        let sh = shell(HostOs::MacOs, "");
        let steps = ffmpeg_steps(HostOs::MacOs, &pins, "/Users/x", 2, &sh);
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
    fn dav1d_dylib_name_is_the_versioned_file_not_the_symlink() {
        assert_eq!(
            dav1d_dylib_name(&strings(&[
                "libdav1d.dylib",
                "libdav1d.7.dylib",
                "pkgconfig"
            ])),
            Some("libdav1d.7.dylib".to_owned())
        );
        assert_eq!(
            dav1d_dylib_name(&strings(&["libdav1d.7.dylib", "libdav1d.dylib"])),
            Some("libdav1d.7.dylib".to_owned())
        );
        assert_eq!(
            dav1d_dylib_name(&strings(&["libdav1d.dylib", "libdav1d.a"])),
            None
        );
        assert_eq!(dav1d_dylib_name(&strings(&["libother.7.dylib"])), None);
        assert_eq!(dav1d_dylib_name(&[]), None);
    }

    #[test]
    fn dav1d_install_name_step_sets_an_rpath_id() {
        assert_eq!(
            dav1d_install_name_step("/ws", "libdav1d.7.dylib"),
            Step {
                program: "install_name_tool".to_owned(),
                args: strings(&[
                    "-id",
                    "@rpath/libdav1d.7.dylib",
                    "/ws/.ffmpeg/install/lib/libdav1d.7.dylib"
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
            run_path_check(HostOs::MacOs, "/ws"),
            Some(Step {
                program: "otool".to_owned(),
                args: strings(&["-l", "/ws/.ffmpeg/install/lib/libavcodec.dylib"])
            })
        );
        assert_eq!(run_path_check(HostOs::Linux, "/ws"), None);
        assert_eq!(run_path_check(HostOs::Windows, r"C:\ws"), None);
    }

    #[test]
    fn run_path_problem_requires_a_loader_path_rpath() {
        assert_eq!(run_path_problem(HostOs::MacOs, OTOOL_L_OK), None);
        let other = OTOOL_L_OK.replace("@loader_path", "/Users/runner/lib");
        assert!(
            run_path_problem(HostOs::MacOs, &other)
                .unwrap()
                .contains("@loader_path")
        );
        assert!(run_path_problem(HostOs::MacOs, "").is_some());
        // An install name that merely contains the text is not an LC_RPATH.
        let lookalike =
            "Load command 3\n          cmd LC_ID_DYLIB\n         name @loader_path (offset 24)\n";
        assert!(run_path_problem(HostOs::MacOs, lookalike).is_some());
        // A path line after a different command does not count.
        let stray = "Load command 3\n          cmd LC_RPATH\n      cmdsize 32\n         path /x (offset 12)\nLoad command 4\n          cmd LC_ID_DYLIB\n         path @loader_path (offset 12)\n";
        assert!(run_path_problem(HostOs::MacOs, stray).is_some());
        assert_eq!(run_path_problem(HostOs::Linux, ""), None);
        assert_eq!(run_path_problem(HostOs::Windows, ""), None);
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
            required_tools(os)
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
                "otool"
            ]
        );
        assert_eq!(
            names(HostOs::Windows),
            ["curl", "cl", "cmake", "meson", "ninja"]
        );
        let linux = required_tools(HostOs::Linux);
        assert!(linux.iter().all(|t| t.version_arg == "--version"));
        assert!(
            linux
                .iter()
                .any(|t| t.hint.contains("nasm meson ninja-build"))
        );
        let macos = required_tools(HostOs::MacOs);
        assert!(
            macos
                .iter()
                .any(|t| t.hint == "brew install meson ninja pkgconf")
        );
        assert_eq!(macos.last().unwrap().program, "otool");
        assert!(macos.iter().all(|t| t.version_arg == "--version"));
        let windows = required_tools(HostOs::Windows);
        assert!(windows[1].hint.contains("Developer PowerShell"));
        assert_eq!(windows[1].version_arg, "/?");
        assert!(windows.iter().any(|t| t.hint == "pip install meson ninja"));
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
