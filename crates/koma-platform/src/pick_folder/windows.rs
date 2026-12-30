//! Windows folder dialog stub until a native adapter is built and tested on Windows (D27).

use std::path::PathBuf;

use super::PickError;

pub(crate) fn pick(_title: &str) -> Result<Option<PathBuf>, PickError> {
    Err(PickError::Unsupported)
}
