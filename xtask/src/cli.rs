//! Command-line parsing for `cargo xtask`.

/// A command `cargo xtask` can run.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Runs every gate; the mutation gate tests the diff against `base`.
    Ci {
        /// The revision whose merge base with `HEAD` the diff starts from.
        base: String,
        /// Only this shard of the mutants, such as `1/2` (counted from 0), when given.
        shard: Option<String>,
        /// Run cargo-mutants in place; only safe in a throwaway CI checkout.
        in_place: bool,
        /// Skip the mutation gate; the arm64 CI jobs use it.
        no_mutants: bool,
    },
    /// Runs only the mutation gate of `ci`, as CI does for the second shard.
    Mutants {
        /// The revision whose merge base with `HEAD` the diff starts from.
        base: String,
        /// Only this shard of the mutants, such as `1/2` (counted from 0), when given.
        shard: Option<String>,
        /// Run cargo-mutants in place; only safe in a throwaway CI checkout.
        in_place: bool,
    },
    /// Checks links, anchors, crate READMEs and the ADR index.
    CheckDocs,
    /// Checks that every copy of the app identity agrees.
    CheckIdentity,
    /// Checks that no entry of `koma-features` was left behind by a dependency change.
    CheckFeatures,
    /// Checks that files named after a system are compiled on that system only.
    CheckOsFiles,
    /// Validates `docs/testing/coverage-exclusions.md`.
    CheckExclusions,
    /// Lints `.slint` files for literals that must be theme tokens.
    LintTokens,
    /// Runs mutation testing on the whole workspace, without the time budget.
    MutantsFull {
        /// Only this shard of the mutants, such as `1/6` (counted from 0), when given.
        shard: Option<String>,
    },
    /// Measures the frame times of the real window.
    Perf {
        /// The machine class whose baseline the table is saved as, when given.
        save: Option<String>,
    },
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
    /// Prepares the checks of Windows and macOS on Linux.
    CrossSetup {
        /// Whether Microsoft's licence of the Windows SDK and C runtime is accepted.
        accept_license: bool,
    },
    /// Runs the gates of `ci` for Windows, the tests under Wine.
    Windows {
        /// The revision whose merge base with `HEAD` the diff of the mutants starts from.
        base: String,
    },
    /// Runs clippy for macOS.
    Macos,
    /// Runs one test binary for the mutation gate; cargo calls it as the target runner.
    TestRunner {
        /// The test binary.
        program: String,
        /// The arguments cargo passes to it.
        args: Vec<String>,
    },
    /// Signs one Windows file when a certificate is configured.
    SignWindows {
        /// The file to sign.
        path: String,
    },
}

/// Printed when the command is missing or unknown.
pub const USAGE: &str = "usage: cargo xtask <command>

commands:
  ci [--base <rev>] [--shard <k/n>] [--in-place] [--no-mutants]
                     run every gate; mutants test the diff against <rev> (default HEAD),
                     only shard k of n (counted from 0) when given; --in-place mutates
                     the source tree, so use it only in a throwaway CI checkout;
                     --no-mutants skips the mutation gate (the arm64 CI jobs)
  check-docs         check links, anchors, crate READMEs and the ADR index
  check-identity     check that the Flatpak files, authors and Windows metadata match the identity
  check-features     check that every koma-features entry is a dependency another crate has
  check-os-files     check that linux.rs, macos.rs and windows.rs are declared for that system only
  check-exclusions   validate docs/testing/coverage-exclusions.md
  lint-tokens        reject colour, length and duration literals outside the theme
  ffmpeg build       build FFmpeg from the pinned sources into .ffmpeg/install
  ffmpeg env         print the environment that makes the built FFmpeg usable
  mutants [--base <rev>] [--shard <k/n>] [--in-place]
                     run only the mutation gate of ci
  mutants-full [--shard <k/n>]
                     mutation-test the whole workspace, only shard k of n when given
  cross-setup [--accept-microsoft-license]
                     prepare the Windows and macOS checks on Linux (ADR-0069)
  windows [--base <rev>]
                     run clippy, tests under Wine, doc tests and mutants for Windows
  macos              run clippy for macOS
  perf [--save <class>]
                     play scenes in the real window three times and print the frame times; --save
                     writes them to docs/testing/perf/<class>.md (Linux only)
  package            build and check the installable packages for this OS
  release-check --tag <tag>  check the tag names the workspace version and is on origin/main
  sign-windows <path>  sign a Windows file when KOMA_WINDOWS_* variables are set
  test-runner <program> [args]  run a test binary (cargo's target runner in the mutation gate)";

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
        ["ci", rest @ ..] => diff_options(rest, true).map(|options| Command::Ci {
            base: options.base,
            shard: options.shard,
            in_place: options.in_place,
            no_mutants: options.no_mutants,
        }),
        ["mutants", rest @ ..] => diff_options(rest, false).map(|options| Command::Mutants {
            base: options.base,
            shard: options.shard,
            in_place: options.in_place,
        }),
        ["check-docs"] => Ok(Command::CheckDocs),
        ["check-identity"] => Ok(Command::CheckIdentity),
        ["check-features"] => Ok(Command::CheckFeatures),
        ["check-os-files"] => Ok(Command::CheckOsFiles),
        ["check-exclusions"] => Ok(Command::CheckExclusions),
        ["lint-tokens"] => Ok(Command::LintTokens),
        ["ffmpeg", "build"] => Ok(Command::FfmpegBuild),
        ["ffmpeg", "env"] => Ok(Command::FfmpegEnv),
        ["mutants-full"] => Ok(Command::MutantsFull { shard: None }),
        ["mutants-full", "--shard", shard] if !shard.starts_with('-') => Ok(Command::MutantsFull {
            shard: Some((*shard).to_owned()),
        }),
        ["cross-setup"] => Ok(Command::CrossSetup {
            accept_license: false,
        }),
        ["cross-setup", "--accept-microsoft-license"] => Ok(Command::CrossSetup {
            accept_license: true,
        }),
        ["windows"] => Ok(Command::Windows {
            base: "HEAD".to_owned(),
        }),
        ["windows", "--base", base] if !base.starts_with('-') => Ok(Command::Windows {
            base: (*base).to_owned(),
        }),
        ["macos"] => Ok(Command::Macos),
        ["perf"] => Ok(Command::Perf { save: None }),
        ["perf", "--save", class] => Ok(Command::Perf {
            save: Some((*class).to_owned()),
        }),
        ["package"] => Ok(Command::Package),
        ["release-check", "--tag", tag] => Ok(Command::ReleaseCheck {
            tag: (*tag).to_owned(),
        }),
        [crate::runner::COMMAND, program, args @ ..] => Ok(Command::TestRunner {
            program: (*program).to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        }),
        ["sign-windows", path] => Ok(Command::SignWindows {
            path: (*path).to_owned(),
        }),
        _ => Err(USAGE.to_owned()),
    }
}

/// The options shared by `ci` and `mutants`; `no_mutants` is accepted only for `ci`.
struct DiffOptions {
    base: String,
    shard: Option<String>,
    in_place: bool,
    no_mutants: bool,
}

/// Reads `--base <rev>`, `--shard <k/n>`, `--in-place` and, when `allow_no_mutants`, `--no-mutants`, each at most
/// once and in any order; the base defaults to `HEAD`. `--no-mutants` cannot be combined with `--shard` or
/// `--in-place`.
fn diff_options(mut rest: &[&str], allow_no_mutants: bool) -> Result<DiffOptions, String> {
    let (mut base, mut shard, mut in_place, mut no_mutants) = (None, None, false, false);
    while let Some((flag, tail)) = rest.split_first() {
        match *flag {
            "--in-place" => {
                if in_place {
                    return Err(USAGE.to_owned());
                }
                in_place = true;
                rest = tail;
            }
            "--no-mutants" => {
                if !allow_no_mutants || no_mutants {
                    return Err(USAGE.to_owned());
                }
                no_mutants = true;
                rest = tail;
            }
            "--base" | "--shard" => {
                let Some((value, tail)) = tail.split_first() else {
                    return Err(USAGE.to_owned());
                };
                if value.starts_with('-') {
                    return Err(USAGE.to_owned());
                }
                let slot = if *flag == "--base" {
                    &mut base
                } else {
                    &mut shard
                };
                if slot.replace((*value).to_owned()).is_some() {
                    return Err(USAGE.to_owned());
                }
                rest = tail;
            }
            _ => return Err(USAGE.to_owned()),
        }
    }
    if no_mutants && (shard.is_some() || in_place) {
        return Err(USAGE.to_owned());
    }
    Ok(DiffOptions {
        base: base.unwrap_or_else(|| "HEAD".to_owned()),
        shard,
        in_place,
        no_mutants,
    })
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
                base: "HEAD".to_owned(),
                shard: None,
                in_place: false,
                no_mutants: false,
            })
        );
    }

    #[test]
    fn ci_accepts_base() {
        assert_eq!(
            parse(&args(&["ci", "--base", "origin/main"])),
            Ok(Command::Ci {
                base: "origin/main".to_owned(),
                shard: None,
                in_place: false,
                no_mutants: false,
            })
        );
    }

    #[test]
    fn ci_accepts_a_shard_before_or_after_the_base() {
        let expected = Ok(Command::Ci {
            base: "origin/main".to_owned(),
            shard: Some("1/2".to_owned()),
            in_place: false,
            no_mutants: false,
        });
        assert_eq!(
            parse(&args(&["ci", "--base", "origin/main", "--shard", "1/2"])),
            expected
        );
        assert_eq!(
            parse(&args(&["ci", "--shard", "1/2", "--base", "origin/main"])),
            expected
        );
    }

    #[test]
    fn ci_shard_without_base_defaults_base_to_head() {
        assert_eq!(
            parse(&args(&["ci", "--shard", "0/2"])),
            Ok(Command::Ci {
                base: "HEAD".to_owned(),
                shard: Some("0/2".to_owned()),
                in_place: false,
                no_mutants: false,
            })
        );
    }

    #[test]
    fn ci_accepts_no_mutants_in_any_position() {
        let expected = Ok(Command::Ci {
            base: "origin/main".to_owned(),
            shard: None,
            in_place: false,
            no_mutants: true,
        });
        assert_eq!(
            parse(&args(&["ci", "--no-mutants", "--base", "origin/main"])),
            expected
        );
        assert_eq!(
            parse(&args(&["ci", "--base", "origin/main", "--no-mutants"])),
            expected
        );
        assert_eq!(
            parse(&args(&["ci", "--no-mutants"])),
            Ok(Command::Ci {
                base: "HEAD".to_owned(),
                shard: None,
                in_place: false,
                no_mutants: true,
            })
        );
    }

    #[test]
    fn no_mutants_is_usage_error_with_mutants_or_other_mutant_options() {
        for bad in [
            &["ci", "--no-mutants", "--no-mutants"][..],
            &["ci", "--no-mutants", "--shard", "0/2"],
            &["ci", "--no-mutants", "--in-place"],
            &["mutants", "--no-mutants"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn ci_options_given_twice_or_unknown_are_usage_errors() {
        assert!(parse(&args(&["ci", "--base", "a", "--base", "b"])).is_err());
        assert!(parse(&args(&["ci", "--shard", "0/2", "--shard", "1/2"])).is_err());
        assert!(parse(&args(&["ci", "--jobs", "2"])).is_err());
        assert!(parse(&args(&["ci", "--shard"])).is_err());
        assert!(parse(&args(&["ci", "--in-place", "--in-place"])).is_err());
        assert!(parse(&args(&["ci", "--base", "--in-place"])).is_err());
        assert!(parse(&args(&["ci", "--shard", "--in-place"])).is_err());
    }

    #[test]
    fn parses_the_test_runner_with_its_arguments() {
        assert_eq!(
            parse(&args(&[
                "test-runner",
                "t",
                "-Zunstable-options",
                "--fail-fast"
            ])),
            Ok(Command::TestRunner {
                program: "t".to_owned(),
                args: args(&["-Zunstable-options", "--fail-fast"]),
            })
        );
        assert!(parse(&args(&["test-runner"])).is_err());
    }

    #[test]
    fn parses_mutants() {
        assert_eq!(
            parse(&args(&["mutants"])),
            Ok(Command::Mutants {
                base: "HEAD".to_owned(),
                shard: None,
                in_place: false,
            })
        );
        assert_eq!(
            parse(&args(&[
                "mutants",
                "--base",
                "origin/main",
                "--shard",
                "1/2"
            ])),
            Ok(Command::Mutants {
                base: "origin/main".to_owned(),
                shard: Some("1/2".to_owned()),
                in_place: false,
            })
        );
        assert!(parse(&args(&["mutants", "--base"])).is_err());
        assert!(parse(&args(&["mutants", "--in-place", "--in-place"])).is_err());
        assert!(parse(&args(&["mutants", "--base", "--in-place"])).is_err());
        assert!(parse(&args(&["mutants", "--shard", "--in-place"])).is_err());
    }

    #[test]
    fn ci_and_mutants_accept_in_place_in_any_position() {
        let expected = Ok(Command::Ci {
            base: "origin/main".to_owned(),
            shard: Some("0/2".to_owned()),
            in_place: true,
            no_mutants: false,
        });
        assert_eq!(
            parse(&args(&[
                "ci",
                "--in-place",
                "--base",
                "origin/main",
                "--shard",
                "0/2"
            ])),
            expected
        );
        assert_eq!(
            parse(&args(&[
                "ci",
                "--base",
                "origin/main",
                "--in-place",
                "--shard",
                "0/2"
            ])),
            expected
        );
        assert_eq!(
            parse(&args(&[
                "ci",
                "--base",
                "origin/main",
                "--shard",
                "0/2",
                "--in-place"
            ])),
            expected
        );

        let mutants = Ok(Command::Mutants {
            base: "HEAD".to_owned(),
            shard: Some("1/2".to_owned()),
            in_place: true,
        });
        assert_eq!(
            parse(&args(&["mutants", "--shard", "1/2", "--in-place"])),
            mutants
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
        assert_eq!(
            parse(&args(&["mutants-full"])),
            Ok(Command::MutantsFull { shard: None })
        );
    }

    #[test]
    fn mutants_full_accepts_a_shard() {
        assert_eq!(
            parse(&args(&["mutants-full", "--shard", "5/6"])),
            Ok(Command::MutantsFull {
                shard: Some("5/6".to_owned())
            })
        );
    }

    #[test]
    fn mutants_full_takes_one_shard_and_nothing_else() {
        for bad in [
            &["mutants-full", "--shard"][..],
            &["mutants-full", "--shard", "--in-place"],
            &["mutants-full", "--shard", "0/6", "--shard", "1/6"],
            &["mutants-full", "--in-place"],
            &["mutants-full", "--base", "origin/main"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn cli_parses_ffmpeg_build_and_env() {
        assert_eq!(parse(&args(&["ffmpeg", "build"])), Ok(Command::FfmpegBuild));
        assert_eq!(parse(&args(&["ffmpeg", "env"])), Ok(Command::FfmpegEnv));
        assert!(parse(&args(&["ffmpeg"])).is_err());
        assert!(parse(&args(&["ffmpeg", "build", "x"])).is_err());
    }

    #[test]
    fn parses_check_os_files() {
        assert_eq!(parse(&args(&["check-os-files"])), Ok(Command::CheckOsFiles));
    }

    #[test]
    fn perf_is_parsed() {
        assert_eq!(parse(&args(&["perf"])), Ok(Command::Perf { save: None }));
        assert_eq!(
            parse(&args(&["perf", "--save", "linux-laptop-amd"])),
            Ok(Command::Perf {
                save: Some("linux-laptop-amd".to_owned())
            })
        );
        for bad in [
            &["perf", "--save"][..],
            &["perf", "x"],
            &["perf", "--save", "a", "b"],
        ] {
            assert_eq!(parse(&args(bad)), Err(USAGE.to_owned()), "{bad:?}");
        }
        assert!(USAGE.contains("\n  perf [--save <class>]\n"));
    }

    #[test]
    fn parses_check_features() {
        assert_eq!(
            parse(&args(&["check-features"])),
            Ok(Command::CheckFeatures)
        );
    }

    #[test]
    fn parses_check_identity() {
        assert_eq!(
            parse(&args(&["check-identity"])),
            Ok(Command::CheckIdentity)
        );
    }

    #[test]
    fn parses_cross_setup_with_and_without_the_licence() {
        assert_eq!(
            parse(&args(&["cross-setup"])),
            Ok(Command::CrossSetup {
                accept_license: false
            })
        );
        assert_eq!(
            parse(&args(&["cross-setup", "--accept-microsoft-license"])),
            Ok(Command::CrossSetup {
                accept_license: true
            })
        );
        assert!(parse(&args(&["cross-setup", "--accept"])).is_err());
    }

    #[test]
    fn parses_windows_with_its_base_and_macos() {
        assert_eq!(
            parse(&args(&["windows"])),
            Ok(Command::Windows {
                base: "HEAD".to_owned()
            })
        );
        assert_eq!(
            parse(&args(&["windows", "--base", "origin/main"])),
            Ok(Command::Windows {
                base: "origin/main".to_owned()
            })
        );
        assert_eq!(parse(&args(&["macos"])), Ok(Command::Macos));
        for bad in [
            &["windows", "--base"][..],
            &["windows", "--base", "--x"],
            &["windows", "--shard", "0/2"],
            &["macos", "--base", "a"],
        ] {
            assert!(parse(&args(bad)).is_err(), "{bad:?}");
        }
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
