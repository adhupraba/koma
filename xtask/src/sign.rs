//! Secret-gated Windows code signing, called by `cargo-packager` through its `signCommand`.

use crate::system::System;
use anyhow::bail;
use std::io::Write;

const SIGNTOOL: &str = "KOMA_SIGNTOOL";
const PFX: &str = "KOMA_WINDOWS_PFX";
const PASSWORD: &str = "KOMA_WINDOWS_PFX_PASSWORD";
const TIMESTAMP_URL: &str = "KOMA_WINDOWS_TIMESTAMP_URL";

/// Signs `path` with a PFX certificate and verifies the signature, or skips when nothing is configured.
///
/// An empty variable counts as unset, because GitHub Actions passes an empty string for a missing secret.
/// Errors never contain the signtool command line, because it holds the certificate password.
///
/// # Errors
/// Fails when only some variables are set (naming the missing ones), or when `signtool` cannot start,
/// fails to sign or fails to verify.
pub fn windows(path: &str, sys: &mut dyn System, out: &mut dyn Write) -> anyhow::Result<bool> {
    let names = [SIGNTOOL, PFX, PASSWORD, TIMESTAMP_URL];
    let values: Vec<Option<String>> = names
        .iter()
        .map(|name| sys.env_var(name).filter(|value| !value.is_empty()))
        .collect();
    let [Some(signtool), Some(pfx), Some(password), Some(url)] = values.as_slice() else {
        if values.iter().all(Option::is_none) {
            let _ = writeln!(out, "[skipped] signing {path}: no Windows certificate");
            return Ok(true);
        }
        let missing: Vec<&str> = names
            .iter()
            .zip(&values)
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| *name)
            .collect();
        bail!(
            "incomplete Windows signing configuration, missing: {}",
            missing.join(", ")
        );
    };
    let sign = [
        "sign", "/fd", "SHA256", "/f", pfx, "/p", password, "/tr", url, "/td", "SHA256", path,
    ];
    signtool_step(sys, signtool, "sign", &sign, path)?;
    signtool_step(sys, signtool, "verify", &["verify", "/pa", path], path)?;
    let _ = writeln!(out, "[ok] signed {path}");
    Ok(true)
}

/// Runs one `signtool` step; a failure names the step and the path, never the arguments.
fn signtool_step(
    sys: &mut dyn System,
    signtool: &str,
    step: &str,
    args: &[&str],
    path: &str,
) -> anyhow::Result<()> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    match sys.run(signtool, &args) {
        Ok(outcome) if outcome.success => Ok(()),
        _ => bail!("signtool {step} failed for {path}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_system::FakeSystem;

    const PASSWORD: &str = "s3cr3t-Pw";
    const SIGN: &str =
        "st sign /fd SHA256 /f cert.pfx /p s3cr3t-Pw /tr https://ts.example /td SHA256 koma.exe";
    const VERIFY: &str = "st verify /pa koma.exe";

    fn configured() -> FakeSystem {
        FakeSystem::default()
            .with_env("KOMA_SIGNTOOL", "st")
            .with_env("KOMA_WINDOWS_PFX", "cert.pfx")
            .with_env("KOMA_WINDOWS_PFX_PASSWORD", PASSWORD)
            .with_env("KOMA_WINDOWS_TIMESTAMP_URL", "https://ts.example")
    }

    fn sign(sys: &mut FakeSystem) -> (anyhow::Result<bool>, String) {
        let mut out = Vec::new();
        let result = windows("koma.exe", sys, &mut out);
        (result, String::from_utf8(out).unwrap())
    }

    #[test]
    fn skips_without_any_variable() {
        let mut sys = FakeSystem::default().with_env("KOMA_SIGNTOOL", "");
        let (result, out) = sign(&mut sys);
        assert!(result.unwrap());
        assert_eq!(out, "[skipped] signing koma.exe: no Windows certificate\n");
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn signs_and_verifies_with_all_variables() {
        let mut sys = configured();
        let (result, out) = sign(&mut sys);
        assert!(result.unwrap());
        assert_eq!(sys.commands, [SIGN, VERIFY]);
        assert!(!out.contains(PASSWORD));
    }

    #[test]
    fn partial_configuration_fails_naming_missing_variables() {
        let mut sys = FakeSystem::default()
            .with_env("KOMA_WINDOWS_PFX", "cert.pfx")
            .with_env("KOMA_WINDOWS_PFX_PASSWORD", PASSWORD);
        let (result, out) = sign(&mut sys);
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("KOMA_SIGNTOOL, KOMA_WINDOWS_TIMESTAMP_URL"),
            "{error}"
        );
        assert!(!error.contains("KOMA_WINDOWS_PFX"), "{error}");
        assert!(!error.contains(PASSWORD) && !out.contains(PASSWORD));
        assert!(sys.commands.is_empty());
    }

    #[test]
    fn failed_signing_fails() {
        let mut sys = configured().with_run(SIGN, false, 0);
        let (result, out) = sign(&mut sys);
        let error = result.unwrap_err().to_string();
        assert_eq!(error, "signtool sign failed for koma.exe");
        assert!(!error.contains(PASSWORD) && !out.contains(PASSWORD));
        assert_eq!(sys.commands, [SIGN]);
    }

    #[test]
    fn unstartable_signtool_fails_without_the_command_line() {
        let mut sys = configured().with_unstartable(SIGN);
        let (result, out) = sign(&mut sys);
        let error = format!("{:#}", result.unwrap_err());
        assert_eq!(error, "signtool sign failed for koma.exe");
        assert!(!out.contains(PASSWORD));
    }

    #[test]
    fn failed_verification_fails() {
        let mut sys = configured().with_run(VERIFY, false, 0);
        let (result, out) = sign(&mut sys);
        assert_eq!(
            result.unwrap_err().to_string(),
            "signtool verify failed for koma.exe"
        );
        assert!(!out.contains(PASSWORD));
    }

    #[test]
    fn output_never_contains_the_password() {
        let (_, out) = sign(&mut configured());
        assert!(out.contains("koma.exe"));
        assert!(!out.contains(PASSWORD));
    }
}
