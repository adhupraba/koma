//! Windows second-launch activation stub until a native adapter is built on Windows (ADR-0061).
#![forbid(unsafe_code)]

use std::path::Path;

use super::{Activation, HandoverError};

pub(crate) struct Server;

pub(crate) fn notify_running(
    _file: Option<&Path>,
    _token: Option<&str>,
) -> Result<(), HandoverError> {
    Err(HandoverError::Unsupported)
}

pub(crate) fn start_server(
    _handler: Box<dyn Fn(Activation) + Send + 'static>,
) -> Result<Server, HandoverError> {
    Err(HandoverError::Unsupported)
}
