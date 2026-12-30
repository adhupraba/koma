use super::{CAN_PICK_FOLDERS, PickError};

#[test]
fn error_messages_and_capability_flag_are_consistent() {
    assert_eq!(CAN_PICK_FOLDERS, cfg!(target_os = "linux"));
    assert_eq!(
        PickError::Unsupported.to_string(),
        "choosing a folder is not supported on this platform yet"
    );
    assert_eq!(
        PickError::Unavailable.to_string(),
        "folder dialog service is unavailable"
    );
}

#[cfg(not(target_os = "linux"))]
#[test]
fn pick_folder_returns_unsupported_on_windows_and_macos() {
    assert_eq!(
        super::pick_folder("Add folder"),
        Err(PickError::Unsupported)
    );
}
