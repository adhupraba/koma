//! macOS file-manager reveal stub until native `NSWorkspace` support is tested (ADR-0061).

use std::path::Path;

use super::RevealError;

pub(crate) fn reveal(_path: &Path) -> Result<(), RevealError> {
    Err(RevealError::Unsupported)
}
