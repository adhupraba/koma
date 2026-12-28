use super::*;

#[test]
fn builds_linux_dialog_commands_in_order() {
    let commands = linux_dialog_commands("Koma", "Vulkan is required.");
    assert_eq!(commands[0].program, "zenity");
    assert_eq!(
        commands[0].args,
        [
            "--error",
            "--no-markup",
            "--title",
            "Koma",
            "--text",
            "Vulkan is required.",
        ]
    );
    assert_eq!(commands[1].program, "kdialog");
    assert_eq!(
        commands[1].args,
        ["--title", "Koma", "--error", "Vulkan is required."]
    );
    assert_eq!(commands[2].program, "xmessage");
    assert_eq!(commands[2].args, ["-center", "Koma: Vulkan is required."]);
}

#[test]
fn stops_at_first_dialog_that_runs() {
    let commands = linux_dialog_commands("Koma", "Body");
    let mut tried = Vec::new();
    let shown = try_dialog_commands(&commands, &mut |program, _| {
        tried.push(program.to_owned());
        match program {
            "zenity" => Err(io::ErrorKind::NotFound.into()),
            "kdialog" => Ok(true),
            _ => unreachable!(),
        }
    });
    assert!(shown);
    assert_eq!(tried, ["zenity", "kdialog"]);
}

#[test]
fn returns_false_when_all_dialogs_fail_or_decline() {
    let commands = linux_dialog_commands("Koma", "Body");
    let mut tried = Vec::new();
    let shown = try_dialog_commands(&commands, &mut |program, _| {
        tried.push(program.to_owned());
        match program {
            "zenity" => Err(io::ErrorKind::NotFound.into()),
            "kdialog" => Ok(false),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    });
    assert!(!shown);
    assert_eq!(tried, ["zenity", "kdialog", "xmessage"]);
}

#[test]
fn alert_error_messages_are_static() {
    assert_eq!(
        AlertError::Unsupported.to_string(),
        "native error dialogs are not supported on this platform yet"
    );
    assert_eq!(
        AlertError::Unavailable.to_string(),
        "no native error dialog is available"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn unsupported_platforms_return_unsupported() {
    assert_eq!(show_error("Koma", "Body"), Err(AlertError::Unsupported));
}
