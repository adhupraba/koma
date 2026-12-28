//! Windows native error dialog stub until a native adapter is built on Windows (ADR-0061).
#![forbid(unsafe_code)]

pub(crate) fn show_error(_title: &str, _body: &str) -> bool {
    false
}
