//! Command-line parsing for `cargo xtask`.

/// A command `cargo xtask` can run.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Runs every gate; the mutation gate tests the diff against `base`.
    Ci {
        /// The revision whose merge base with `HEAD` the diff starts from.
        base: String,
    },
    /// Checks links, anchors, crate READMEs and the ADR index.
    CheckDocs,
    /// Checks that every copy of the app identity agrees.
    CheckIdentity,
    /// Validates `docs/testing/coverage-exclusions.md`.
    CheckExclusions,
    /// Lints `.slint` files for literals that must be theme tokens.
    LintTokens,
    /// Runs mutation testing on the whole workspace, without the time budget.
    MutantsFull,
    /// Builds and checks the installable packages for this OS.
    Package,
    /// Checks that a release tag matches the workspace version and is on `origin/main`.
    ReleaseCheck {
        /// The tag, such as `v0.1.0`.
        tag: String,
    },
    /// Builds FFmpeg from the pinned sources into `.ffmpeg/install`.
    FfmpegBuild,
    /// Prints the environment that makes the built FFmpeg usable.
    FfmpegEnv,
    /// Signs one Windows file when a certificate is configured.
    SignWindows {
        /// The file to sign.
        path: String,
    },
}

/// Printed when the command is missing or unknown.
pub const USAGE: &str = "usage: cargo xtask <command>

commands:
  ci [--base <rev>]  run every gate; mutants test the diff against <rev> (default HEAD)
  check-docs         check links, anchors, crate READMEs and the ADR index
  check-identity     check that the Flatpak files, authors and Windows metadata match the identity
  check-exclusions   validate docs/testing/coverage-exclusions.md
  lint-tokens        reject colour, length and duration literals outside the theme
  ffmpeg build       build FFmpeg from the pinned sources into .ffmpeg/install
  ffmpeg env         print the environment that makes the built FFmpeg usable
  mutants-full       mutation-test the whole workspace
  package            build and check the installable packages for this OS
  release-check --tag <tag>  check the tag names the workspace version and is on origin/main
  sign-windows <path>  sign a Windows file when KOMA_WINDOWS_* variables are set";

/// Parses the arguments that follow the program name.
///
/// # Errors
/// Returns [`USAGE`] when the command is missing, unknown or has extra arguments.
pub fn parse(args: &[String]) -> Result<Command, String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["ci"] => Ok(Command::Ci {
            base: "HEAD".to_owned(),
        }),
        ["ci", "--base", base] => Ok(Command::Ci {
            base: (*base).to_owned(),
        }),
        ["check-docs"] => Ok(Command::CheckDocs),
        ["check-identity"] => Ok(Command::CheckIdentity),
        ["check-exclusions"] => Ok(Command::CheckExclusions),
        ["lint-tokens"] => Ok(Command::LintTokens),
        ["ffmpeg", "build"] => Ok(Command::FfmpegBuild),
        ["ffmpeg", "env"] => Ok(Command::FfmpegEnv),
        ["mutants-full"] => Ok(Command::MutantsFull),
        ["package"] => Ok(Command::Package),
        ["release-check", "--tag", tag] => Ok(Command::ReleaseCheck {
            tag: (*tag).to_owned(),
        }),
        ["sign-windows", path] => Ok(Command::SignWindows {
            path: (*path).to_owned(),
        }),
        _ => Err(USAGE.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn parses_check_exclusions() {
        assert_eq!(
            parse(&args(&["check-exclusions"])),
            Ok(Command::CheckExclusions)
        );
    }

    #[test]
    fn ci_defaults_base_to_head() {
        assert_eq!(
            parse(&args(&["ci"])),
            Ok(Command::Ci {
                base: "HEAD".to_owned()
            })
        );
    }

    #[test]
    fn ci_accepts_base() {
        assert_eq!(
            parse(&args(&["ci", "--base", "origin/main"])),
            Ok(Command::Ci {
                base: "origin/main".to_owned()
            })
        );
    }

    #[test]
    fn ci_base_without_value_is_usage_error() {
        assert!(parse(&args(&["ci", "--base"])).is_err());
    }

    #[test]
    fn parses_lint_tokens() {
        assert_eq!(parse(&args(&["lint-tokens"])), Ok(Command::LintTokens));
    }

    #[test]
    fn parses_check_docs() {
        assert_eq!(parse(&args(&["check-docs"])), Ok(Command::CheckDocs));
    }

    #[test]
    fn parses_mutants_full() {
        assert_eq!(parse(&args(&["mutants-full"])), Ok(Command::MutantsFull));
    }

    #[test]
    fn cli_parses_ffmpeg_build_and_env() {
        assert_eq!(parse(&args(&["ffmpeg", "build"])), Ok(Command::FfmpegBuild));
        assert_eq!(parse(&args(&["ffmpeg", "env"])), Ok(Command::FfmpegEnv));
        assert!(parse(&args(&["ffmpeg"])).is_err());
        assert!(parse(&args(&["ffmpeg", "build", "x"])).is_err());
    }

    #[test]
    fn parses_check_identity() {
        assert_eq!(
            parse(&args(&["check-identity"])),
            Ok(Command::CheckIdentity)
        );
    }

    #[test]
    fn parses_package() {
        assert_eq!(parse(&args(&["package"])), Ok(Command::Package));
    }

    #[test]
    fn parses_release_check() {
        assert_eq!(
            parse(&args(&["release-check", "--tag", "v0.1.0"])),
            Ok(Command::ReleaseCheck {
                tag: "v0.1.0".to_owned()
            })
        );
        assert!(parse(&args(&["release-check"])).is_err());
    }

    #[test]
    fn parses_sign_windows() {
        assert_eq!(
            parse(&args(&["sign-windows", "a b.exe"])),
            Ok(Command::SignWindows {
                path: "a b.exe".to_owned()
            })
        );
        assert!(parse(&args(&["sign-windows"])).is_err());
    }

    #[test]
    fn unknown_command_is_usage_error() {
        let error = parse(&args(&["bogus"])).unwrap_err();
        assert!(error.contains("usage: cargo xtask"));
    }

    #[test]
    fn no_command_is_usage_error() {
        let error = parse(&[]).unwrap_err();
        assert!(error.contains("usage: cargo xtask"));
    }

    #[test]
    fn extra_arguments_are_usage_error() {
        assert!(parse(&args(&["check-exclusions", "extra"])).is_err());
    }
}
