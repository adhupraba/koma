//! Koma, the video player: the application crate. For now it only reports its name and version.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod identity;

use std::io::Write;
use std::process::ExitCode;

/// The usage line, printed for `--help` and for arguments Koma does not know.
const USAGE: &str = "usage: koma [--version | --help]";

/// Runs Koma with `args` (after the program name), the embedded `manifest` and the build's `version`.
///
/// No argument or `--version` prints the product name and version; `--help` prints the usage line. Exit codes:
/// 0 on success, 1 when the manifest cannot be read, 2 for an unknown argument. Write errors are ignored.
pub fn main_with(args: &[String], manifest: &str, version: &str, out: &mut dyn Write) -> ExitCode {
    match args {
        [] => {}
        [flag] if flag == "--version" => {}
        [flag] if flag == "--help" => {
            let _ = writeln!(out, "{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            let _ = writeln!(out, "{USAGE}");
            return ExitCode::from(2);
        }
    }
    match identity::parse(manifest, version) {
        Ok(identity) => {
            let _ = writeln!(out, "{} {}", identity.product_name, identity.version);
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(out, "error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::ExitCode;

    const MANIFEST: &str = include_str!("../Cargo.toml");

    fn call(args: &[&str], manifest: &str) -> (ExitCode, String) {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let mut out = Vec::new();
        let code = main_with(&args, manifest, "0.1.0", &mut out);
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn no_arguments_print_name_and_version() {
        assert_eq!(
            call(&[], MANIFEST),
            (ExitCode::SUCCESS, "Koma 0.1.0\n".to_string())
        );
    }

    #[test]
    fn version_flag_prints_name_and_version() {
        assert_eq!(
            call(&["--version"], MANIFEST),
            (ExitCode::SUCCESS, "Koma 0.1.0\n".to_string())
        );
    }

    #[test]
    fn help_prints_usage() {
        assert_eq!(
            call(&["--help"], MANIFEST),
            (
                ExitCode::SUCCESS,
                "usage: koma [--version | --help]\n".to_string()
            )
        );
    }

    #[test]
    fn unknown_argument_is_usage_error() {
        assert_eq!(
            call(&["--play"], MANIFEST),
            (
                ExitCode::from(2),
                "usage: koma [--version | --help]\n".to_string()
            )
        );
    }

    #[test]
    fn broken_manifest_fails_with_message() {
        let (code, out) = call(&[], "[package");
        assert_eq!(code, ExitCode::FAILURE);
        assert!(out.starts_with("error: "), "{out}");
        assert!(out.ends_with('\n'), "{out}");
    }
}
