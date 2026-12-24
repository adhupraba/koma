//! Scripted [`HttpClient`] fake for offline unit tests.

use std::collections::VecDeque;
use std::sync::Mutex;

use koma_core::Interrupt;

use crate::client::{HttpClient, HttpRequest, HttpResponse, NetError};

/// Returns queued responses in FIFO order and records every request received.
#[derive(Debug, Default)]
pub struct FakeHttpClient {
    responses: Mutex<VecDeque<Result<HttpResponse, NetError>>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl FakeHttpClient {
    /// Creates an empty fake client.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enqueues a response or error to be returned by the next [`HttpClient::send`] call.
    pub fn push(&self, result: Result<HttpResponse, NetError>) {
        self.responses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push_back(result);
    }

    /// Enqueues an HTTP 200 response with `body` and `final_url`.
    pub fn push_ok(&self, final_url: impl Into<String>, body: impl Into<Vec<u8>>) {
        self.push(Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
            final_url: final_url.into(),
        }));
    }

    /// Returns a snapshot of all requests passed to [`HttpClient::send`].
    #[must_use]
    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl HttpClient for FakeHttpClient {
    fn send(&self, request: &HttpRequest, interrupt: &Interrupt) -> Result<HttpResponse, NetError> {
        if interrupt.is_triggered() {
            return Err(NetError::Interrupted);
        }
        self.requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(request.clone());
        self.responses
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| Err(NetError::Transport("no scripted response".to_owned())))
    }
}
