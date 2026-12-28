//! Windows native error dialog stub until a native adapter is built on Windows (ADR-0061).
#![forbid(unsafe_code)]

use super::AlertError;

pub(crate) fn show_error(_title: &str, _body: &str) -> Result<(), AlertError> {
    Err(AlertError::Unsupported)
}
