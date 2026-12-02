//! Command-line parsing for `cargo xtask`.

/// A command `cargo xtask` can run.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// Validates `docs/testing/coverage-exclusions.md`.
    CheckExclusions,
}

/// Printed when the command is missing or unknown.
pub const USAGE: &str = "usage: cargo xtask <command>

commands:
  check-exclusions  validate docs/testing/coverage-exclusions.md";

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
        ["check-exclusions"] => Ok(Command::CheckExclusions),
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
