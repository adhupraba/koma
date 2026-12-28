//! Linux native error dialog using `zenity`, `kdialog`, or `xmessage` (ADR-0061).
#![forbid(unsafe_code)]

use std::process::Command;

use super::{linux_dialog_commands, try_dialog_commands};

pub(crate) fn show_error(title: &str, body: &str) -> bool {
    let commands = linux_dialog_commands(title, body);
    // Any completed process means the user saw the dialog (closing it with the window button may exit non-zero).
    try_dialog_commands(&commands, &mut |program, args| {
        Command::new(program).args(args).status().map(|_| true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;
    use std::process::Command as ProcCommand;

    const CHILD: &str = "KOMA_TEST_ALERT_EMPTY_PATH";

    #[test]
    fn returns_false_when_no_dialog_binary_is_on_path() {
        if env::var_os(CHILD).is_some() {
            assert!(!super::super::show_error("Koma", "Body"));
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
}
