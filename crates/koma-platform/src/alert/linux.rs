//! Linux native error dialog using `zenity`, `kdialog`, or `xmessage` (ADR-0061).
#![forbid(unsafe_code)]

use std::process::Command;

use super::{AlertError, linux_dialog_commands, try_dialog_commands};

pub(crate) fn show_error(title: &str, body: &str) -> Result<(), AlertError> {
    let commands = linux_dialog_commands(title, body);
    // Any completed process means the user saw the dialog (closing it with the window button may exit non-zero).
    if try_dialog_commands(&commands, &mut |program, args| {
        Command::new(program).args(args).status().map(|_| true)
    }) {
        Ok(())
    } else {
        Err(AlertError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::process::Command as ProcCommand;

    use super::AlertError;

    const CHILD: &str = "KOMA_TEST_ALERT_EMPTY_PATH";
    const CHILD_OK: &str = "KOMA_TEST_ALERT_STUB_PATH";

    #[test]
    fn returns_false_when_no_dialog_binary_is_on_path() {
        if env::var_os(CHILD).is_some() {
            assert_eq!(
                super::super::show_error("Koma", "Body"),
                Err(AlertError::Unavailable)
            );
            return;
        }
        let name = "alert::linux::tests::returns_false_when_no_dialog_binary_is_on_path";
        let output = ProcCommand::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD, "1")
            .env("PATH", "")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }

    #[test]
    fn returns_true_when_a_dialog_binary_is_on_path() {
        use std::os::unix::fs::PermissionsExt;

        if env::var_os(CHILD_OK).is_some() {
            assert_eq!(super::super::show_error("Koma", "Body"), Ok(()));
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let zenity = dir.path().join("zenity");
        std::fs::write(&zenity, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&zenity, std::fs::Permissions::from_mode(0o755)).unwrap();

        let name = "alert::linux::tests::returns_true_when_a_dialog_binary_is_on_path";
        let output = ProcCommand::new(env::current_exe().unwrap())
            .args([name, "--exact"])
            .env(CHILD_OK, "1")
            .env("PATH", dir.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
    }
}
