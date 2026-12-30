//! HTTP client trait, offline enforcement, manual redirect loop, bounded reads, retries and `ureq` adapter.

use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use koma_core::Interrupt;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::policy::{
    CONNECT_TIMEOUT, MAX_JSON_BYTES, MAX_REDIRECTS, Method, ProviderId, READ_TIMEOUT, SchemePolicy,
    is_redirect_status, is_retryable_status, parse_retry_after, resolve_redirect, retry_delay,
    user_agent, validate_url,
};
use crate::rate_limit::RateLimiter;
use crate::redact::{redact_for_request, redact_user_url};

/// Shared offline-mode switch (ADR-0029). When enabled, third-party internet requests fail immediately with
/// [`NetError::Offline`] while user-configured sources keep working.
#[derive(Clone, Debug, Default)]
pub struct OfflineFlag(Arc<AtomicBool>);

impl OfflineFlag {
    /// Creates a flag with the given initial state.
    #[must_use]
    pub fn new(offline: bool) -> Self {
        Self(Arc::new(AtomicBool::new(offline)))
    }

    /// Returns `true` when offline mode is active.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Updates the offline-mode state.
    pub fn set_offline(&self, offline: bool) {
        self.0.store(offline, Ordering::Release);
    }
}

/// An outgoing HTTP request. Its `Debug` redacts the URL and omits headers and body (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// HTTP method.
    pub method: Method,
    /// Full request URL (never logged or formatted in clear text).
    pub url: String,
    /// Extra request headers (never logged or formatted in clear text).
    pub headers: Vec<(String, String)>,
    /// Optional request body (used for `POST`).
    pub body: Option<Vec<u8>>,
    /// Provider used for per-service rate limiting.
    pub provider: ProviderId,
    /// Whether this targets a third-party internet service stopped by offline mode.
    pub is_third_party: bool,
    /// Allowed URL schemes for the initial request and every redirect hop.
    pub scheme_policy: SchemePolicy,
    /// Maximum allowed response body size in bytes.
    pub max_bytes: u64,
}

impl HttpRequest {
    /// Creates a third-party HTTPS-only `GET` request with [`MAX_JSON_BYTES`].
    #[must_use]
    pub fn get(provider: ProviderId, url: impl Into<String>) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            provider,
            is_third_party: true,
            scheme_policy: SchemePolicy::HttpsOnly,
            max_bytes: MAX_JSON_BYTES,
        }
    }

    /// Creates a third-party HTTPS-only `HEAD` request.
    #[must_use]
    pub fn head(provider: ProviderId, url: impl Into<String>) -> Self {
        Self {
            method: Method::Head,
            url: url.into(),
            headers: Vec::new(),
            body: None,
            provider,
            is_third_party: true,
            scheme_policy: SchemePolicy::HttpsOnly,
            max_bytes: MAX_JSON_BYTES,
        }
    }

    /// Creates a third-party HTTPS-only `POST` request with `body`.
    #[must_use]
    pub fn post(provider: ProviderId, url: impl Into<String>, body: Vec<u8>) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: Vec::new(),
            body: Some(body),
            provider,
            is_third_party: true,
            scheme_policy: SchemePolicy::HttpsOnly,
            max_bytes: MAX_JSON_BYTES,
        }
    }

    /// Adds a request header.
    #[must_use]
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Sets the maximum response body size in bytes.
    #[must_use]
    pub const fn with_max_bytes(mut self, max_bytes: u64) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    /// Marks this request as targeting a user-configured source (allowed in offline mode).
    #[must_use]
    pub const fn user_source(mut self) -> Self {
        self.is_third_party = false;
        self
    }

    /// Permits plain `http` URLs (for user-configured sources only; never third-party services).
    #[must_use]
    pub const fn allow_http(mut self) -> Self {
        self.scheme_policy = SchemePolicy::AllowHttp;
        self
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &redact_for_request(&self.url, self.is_third_party))
            .field("provider", &self.provider)
            .field("is_third_party", &self.is_third_party)
            .field("scheme_policy", &self.scheme_policy)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

/// An HTTP response. Its `Debug` redacts the final URL and omits headers and body (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// HTTP status code.
    pub status: u16,
    /// Response headers (names and values).
    pub headers: Vec<(String, String)>,
    /// Response body bytes.
    pub body: Vec<u8>,
    /// Final URL after following redirects.
    pub final_url: String,
}

impl HttpResponse {
    /// Looks up the first response header matching `name` ASCII case-insensitively.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Parses the `Retry-After` header, when present and valid.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        self.header("retry-after").and_then(parse_retry_after)
    }
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .field("final_url", &redact_user_url(&self.final_url))
            .finish_non_exhaustive()
    }
}

/// Safe errors returned by [`HttpClient`]. Messages never carry raw URLs, query strings, headers or keys (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NetError {
    /// Offline mode blocked a third-party request.
    #[error("offline mode is enabled")]
    Offline,
    /// The URL could not be parsed or had no host.
    #[error("invalid url")]
    InvalidUrl,
    /// The URL scheme is disallowed by the request policy.
    #[error("url scheme rejected")]
    SchemeRejected,
    /// A redirect attempted to downgrade from `https` to `http`.
    #[error("https to http redirect refused")]
    RedirectDowngrade,
    /// More than [`MAX_REDIRECTS`] redirects were encountered.
    #[error("too many redirects")]
    TooManyRedirects,
    /// The response body exceeded the configured byte limit.
    #[error("response body exceeded limit of {limit} bytes")]
    BodyTooLarge {
        /// Maximum allowed size in bytes.
        limit: u64,
    },
    /// The server returned HTTP 429 and retries were exhausted or disallowed.
    #[error("rate limited")]
    RateLimited {
        /// Server-requested wait time, when supplied.
        retry_after: Option<Duration>,
    },
    /// A connection or response read timed out.
    #[error("request timed out")]
    Timeout,
    /// TLS handshake or certificate verification failed.
    #[error("tls verification failed")]
    Tls,
    /// Any non-retryable protocol or request-configuration failure with a redacted message.
    #[error("request error: {0}")]
    Protocol(String),
    /// Any other retryable transport failure with a redacted message.
    #[error("transport error: {0}")]
    Transport(String),
    /// The caller triggered `interrupt`.
    #[error("interrupted")]
    Interrupted,
}

/// Blocking HTTP client abstraction (ADR-0019, ADR-0031).
pub trait HttpClient: Send + Sync {
    /// Executes `request`, stopping promptly when `interrupt` is triggered.
    ///
    /// # Errors
    /// Returns [`NetError`] on policy violations, offline mode, timeouts, TLS errors, body limit violations,
    /// transport failures, or interruption.
    fn send(&self, request: &HttpRequest, interrupt: &Interrupt) -> Result<HttpResponse, NetError>;
}

/// Retry configuration for idempotent requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryConfig {
    /// Maximum number of retry attempts after the initial attempt.
    pub max_retries: u32,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self { max_retries: 3 }
    }
}

/// Default `NetClient` backed by `ureq` with `rustls` (`ring`) and OS certificate verification (ADR-0029, ADR-0065).
pub struct NetClient {
    agent: Agent,
    offline: OfflineFlag,
    limiter: RateLimiter,
    retry: RetryConfig,
    sleep: fn(Duration, &Interrupt) -> bool,
}

impl fmt::Debug for NetClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NetClient")
            .field("offline", &self.offline.is_offline())
            .field("retry", &self.retry)
            .finish_non_exhaustive()
    }
}

impl NetClient {
    /// Creates a new client using the operating system's TLS verifier and default timeouts (ADR-0029).
    #[must_use]
    pub fn new(offline: OfflineFlag) -> Self {
        // ADR-0065: keep `ring` so Windows CI and offline Flatpak builds do not need CMake or NASM for aws-lc-rs.
        #[allow(deprecated)]
        let crypto_provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(crypto_provider)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_resolve(Some(CONNECT_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_send_request(Some(CONNECT_TIMEOUT))
            .timeout_send_body(Some(READ_TIMEOUT))
            .timeout_recv_response(Some(READ_TIMEOUT))
            .timeout_recv_body(Some(READ_TIMEOUT))
            .user_agent(user_agent(env!("CARGO_PKG_VERSION"), std::env::consts::OS))
            .build();
        Self {
            agent: config.into(),
            offline,
            limiter: RateLimiter::new(),
            retry: RetryConfig::default(),
            sleep: interruptible_sleep,
        }
    }

    /// Overrides the retry policy.
    #[must_use]
    pub const fn with_retry(mut self, retry: RetryConfig) -> Self {
        self.retry = retry;
        self
    }

    /// Returns a handle to this client's offline-mode switch.
    #[must_use]
    pub fn offline_flag(&self) -> OfflineFlag {
        self.offline.clone()
    }
}

fn send_with_hop(agent: &Agent, request: &HttpRequest) -> Result<HttpResponse, NetError> {
    let response = match request.method {
        Method::Get => {
            let mut builder = agent.get(&request.url);
            for (name, value) in &request.headers {
                builder = builder.header(name, value);
            }
            builder.call()
        }
        Method::Head => {
            let mut builder = agent.head(&request.url);
            for (name, value) in &request.headers {
                builder = builder.header(name, value);
            }
            builder.call()
        }
        Method::Post => {
            let mut builder = agent.post(&request.url);
            for (name, value) in &request.headers {
                builder = builder.header(name, value);
            }
            builder.send(request.body.as_deref().unwrap_or(&[]))
        }
    }
    .map_err(map_ureq_error)?;

    let status = response.status().as_u16();
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|s| (k.as_str().to_owned(), s.to_owned()))
        })
        .collect();
    let is_redirect = is_redirect_status(status) && response.headers().contains_key("location");
    let body = if is_redirect {
        Vec::new()
    } else {
        let mut reader = response.into_body().into_reader();
        read_bounded(&mut reader, request.max_bytes)?
    };
    Ok(HttpResponse {
        status,
        headers,
        body,
        final_url: request.url.clone(),
    })
}

type HopWork = Box<dyn FnOnce() -> Result<HttpResponse, NetError> + Send>;
type SpawnFn = fn(Box<dyn FnOnce() + Send>) -> std::io::Result<()>;

fn spawn_helper(work: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
    thread::Builder::new()
        .name("koma-net".to_owned())
        .spawn(work)
        .map(drop)
}

fn run_interruptible(
    interrupt: &Interrupt,
    spawn: SpawnFn,
    work: HopWork,
) -> Result<HttpResponse, NetError> {
    if interrupt.is_triggered() {
        return Err(NetError::Interrupted);
    }
    let (tx, rx) = mpsc::sync_channel(1);
    spawn(Box::new(move || {
        let _ = tx.send(work());
    }))
    .map_err(|err| NetError::Transport(format!("spawn: {:?}", err.kind())))?;
    loop {
        match rx.recv_timeout(INTERRUPT_POLL) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {
                if interrupt.is_triggered() {
                    return Err(NetError::Interrupted);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(NetError::Transport("request thread stopped".to_owned()));
            }
        }
    }
}

impl HttpClient for NetClient {
    fn send(&self, request: &HttpRequest, interrupt: &Interrupt) -> Result<HttpResponse, NetError> {
        execute_request(
            request,
            &self.offline,
            &self.limiter,
            self.retry,
            interrupt,
            self.sleep,
            &|hop| {
                let agent = self.agent.clone();
                let hop = hop.clone();
                run_interruptible(
                    interrupt,
                    spawn_helper,
                    Box::new(move || send_with_hop(&agent, &hop)),
                )
            },
        )
    }
}

fn execute_request(
    request: &HttpRequest,
    offline: &OfflineFlag,
    limiter: &RateLimiter,
    retry: RetryConfig,
    interrupt: &Interrupt,
    sleep: fn(Duration, &Interrupt) -> bool,
    transport: &dyn Fn(&HttpRequest) -> Result<HttpResponse, NetError>,
) -> Result<HttpResponse, NetError> {
    if interrupt.is_triggered() {
        return Err(NetError::Interrupted);
    }
    // Before any pacing: offline, the answer is at once and no slot is taken.
    if request.is_third_party && offline.is_offline() {
        return Err(NetError::Offline);
    }
    if request.is_third_party && request.scheme_policy == SchemePolicy::AllowHttp {
        return Err(NetError::SchemeRejected);
    }
    let _ = validate_url(&request.url, request.scheme_policy)?;

    let redacted_url = redact_for_request(&request.url, request.is_third_party);
    tracing::debug!(
        method = ?request.method,
        provider = ?request.provider,
        url = %redacted_url,
        "sending http request"
    );

    let max_attempts = if request.method.is_idempotent() {
        retry.max_retries.saturating_add(1)
    } else {
        1
    };

    let mut attempt = 0u32;
    loop {
        let wait = limiter.reserve_delay(
            request.provider,
            Instant::now(),
            request.provider.default_min_interval(),
        );
        if !wait.is_zero() && !sleep(wait, interrupt) {
            return Err(NetError::Interrupted);
        }
        let outcome = follow_redirects(request, offline, interrupt, transport);
        match outcome {
            Ok(resp) if is_retryable_status(resp.status) && attempt + 1 < max_attempts => {
                let delay = retry_delay(attempt, resp.retry_after());
                if !sleep(delay, interrupt) {
                    return Err(NetError::Interrupted);
                }
                attempt += 1;
            }
            Ok(resp) if resp.status == 429 => {
                return Err(NetError::RateLimited {
                    retry_after: resp.retry_after(),
                });
            }
            Ok(resp) => return Ok(resp),
            Err(err) if is_retryable_error(&err) && attempt + 1 < max_attempts => {
                let delay = retry_delay(attempt, None);
                if !sleep(delay, interrupt) {
                    return Err(NetError::Interrupted);
                }
                attempt += 1;
            }
            Err(err) => return Err(err),
        }
    }
}

fn follow_redirects(
    initial: &HttpRequest,
    offline: &OfflineFlag,
    interrupt: &Interrupt,
    transport: &dyn Fn(&HttpRequest) -> Result<HttpResponse, NetError>,
) -> Result<HttpResponse, NetError> {
    let mut current = initial.clone();
    let mut hops = 0u32;
    loop {
        if interrupt.is_triggered() {
            return Err(NetError::Interrupted);
        }
        // Each hop is a request of its own, after a wait or another answer: offline mode can be on by now.
        if current.is_third_party && offline.is_offline() {
            return Err(NetError::Offline);
        }
        let response = transport(&current)?;
        if !is_redirect_status(response.status) {
            return Ok(response);
        }
        let Some(location) = response.header("location") else {
            return Ok(response);
        };
        if hops == MAX_REDIRECTS {
            return Err(NetError::TooManyRedirects);
        }
        let target = resolve_redirect(&current.url, location, current.scheme_policy)?;
        let rewrite_to_get = (response.status == 303 && current.method != Method::Head)
            || (matches!(response.status, 301 | 302) && current.method == Method::Post);
        if rewrite_to_get {
            current.method = Method::Get;
        }
        if rewrite_to_get || response.status == 303 {
            current.body = None;
            current.headers.retain(|(name, _)| !is_payload_header(name));
        }
        if target.strip_sensitive_headers {
            current
                .headers
                .retain(|(name, _)| !is_sensitive_header(name));
        }
        current.url = target.url;
        hops += 1;
    }
}

fn is_sensitive_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("cookie")
        || name.eq_ignore_ascii_case("proxy-authorization")
        || name.eq_ignore_ascii_case("api-key")
        || name.eq_ignore_ascii_case("x-api-key")
}

fn is_payload_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-length")
        || name.eq_ignore_ascii_case("content-type")
        || name.eq_ignore_ascii_case("content-encoding")
        || name.eq_ignore_ascii_case("content-language")
        || name.eq_ignore_ascii_case("content-location")
        || name.eq_ignore_ascii_case("transfer-encoding")
}

fn is_retryable_error(err: &NetError) -> bool {
    matches!(err, NetError::Timeout | NetError::Transport(_))
}

fn read_bounded(reader: &mut dyn Read, limit: u64) -> Result<Vec<u8>, NetError> {
    let mut buf = Vec::new();
    let take_limit = limit.saturating_add(1);
    reader
        .take(take_limit)
        .read_to_end(&mut buf)
        .map_err(|err| map_io_read_error(&err))?;
    if buf.len() as u64 > limit {
        return Err(NetError::BodyTooLarge { limit });
    }
    Ok(buf)
}

fn map_io_read_error(err: &std::io::Error) -> NetError {
    if is_io_timeout(err) {
        return NetError::Timeout;
    }
    if is_io_rustls(err) {
        return NetError::Tls;
    }
    NetError::Transport(format!("read io: {:?}", err.kind()))
}

fn is_io_rustls(err: &std::io::Error) -> bool {
    err.get_ref()
        .is_some_and(<dyn std::error::Error + Send + Sync + 'static>::is::<rustls::Error>)
}

fn is_io_timeout(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::TimedOut
        || err.get_ref().is_some_and(|e| {
            e.downcast_ref::<ureq::Error>()
                .is_some_and(|u| matches!(u, ureq::Error::Timeout(_)))
        })
}

fn map_ureq_error(err: ureq::Error) -> NetError {
    match err {
        ureq::Error::Timeout(_) => NetError::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::TlsRequired => NetError::Tls,
        ureq::Error::HostNotFound => NetError::Transport("host not found".to_owned()),
        ureq::Error::ConnectionFailed => NetError::Transport("connection failed".to_owned()),
        ureq::Error::ConnectProxyFailed(_) => {
            NetError::Transport("proxy connection failed".to_owned())
        }
        ureq::Error::Io(io_err) if is_io_timeout(&io_err) => NetError::Timeout,
        ureq::Error::Io(io_err) if is_io_rustls(&io_err) => NetError::Tls,
        ureq::Error::Io(io_err) => NetError::Transport(format!("io: {:?}", io_err.kind())),
        ureq::Error::InvalidProxyUrl => NetError::Protocol("invalid proxy url".to_owned()),
        ureq::Error::BadUri(_) => NetError::Protocol("invalid uri".to_owned()),
        ureq::Error::Protocol(_) => NetError::Protocol("protocol error".to_owned()),
        ureq::Error::LargeResponseHeader(_, _) => {
            NetError::Protocol("response header too large".to_owned())
        }
        _ => NetError::Protocol("request failed".to_owned()),
    }
}

const INTERRUPT_POLL: Duration = Duration::from_millis(25);

fn sleep_step(remaining: Duration) -> Option<Duration> {
    (!remaining.is_zero()).then(|| INTERRUPT_POLL.min(remaining))
}

fn interruptible_sleep(duration: Duration, interrupt: &Interrupt) -> bool {
    let deadline = Instant::now() + duration;
    loop {
        if interrupt.is_triggered() {
            return false;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some(chunk) = sleep_step(remaining) else {
            return true;
        };
        std::thread::sleep(chunk);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    fn ok_sleep(_: Duration, _: &Interrupt) -> bool {
        true
    }

    fn cancel_sleep(_: Duration, _: &Interrupt) -> bool {
        false
    }

    fn timeout_transport(_: &HttpRequest) -> Result<HttpResponse, NetError> {
        Err(NetError::Timeout)
    }

    #[test]
    fn request_and_response_debug_redact_secrets_and_bodies() {
        let req = HttpRequest::get(
            ProviderId::Tmdb,
            "https://api.themoviedb.org/3/search/movie?api_key=MYKEY&query=SecretFilm",
        )
        .with_header("Authorization", "Bearer TOPSECRET")
        .with_max_bytes(4096);
        let req_dbg = format!("{req:?}");
        assert!(!req_dbg.contains("MYKEY"), "{req_dbg}");
        assert!(!req_dbg.contains("SecretFilm"), "{req_dbg}");
        assert!(!req_dbg.contains("TOPSECRET"), "{req_dbg}");
        assert!(!req_dbg.contains("Authorization"), "{req_dbg}");
        assert!(req_dbg.contains("api.themoviedb.org"), "{req_dbg}");

        let user_req = HttpRequest::get(ProviderId::Custom, "http://secret-nas.home.lan:8096/item")
            .user_source()
            .allow_http();
        let user_dbg = format!("{user_req:?}");
        assert!(!user_dbg.contains("secret-nas"), "{user_dbg}");
        assert!(!user_dbg.contains("8096"), "{user_dbg}");
        assert!(user_dbg.contains("http#"), "{user_dbg}");

        let resp = HttpResponse {
            status: 200,
            headers: vec![
                ("Set-Cookie".to_owned(), "session=COOKIEVAL".to_owned()),
                ("Retry-After".to_owned(), "3".to_owned()),
            ],
            body: b"SecretBodyPayload".to_vec(),
            final_url: "https://api.themoviedb.org/3/movie/1?api_key=MYKEY".to_owned(),
        };
        assert_eq!(resp.retry_after(), Some(Duration::from_secs(3)));
        let resp_dbg = format!("{resp:?}");
        assert!(!resp_dbg.contains("COOKIEVAL"), "{resp_dbg}");
        assert!(!resp_dbg.contains("SecretBodyPayload"), "{resp_dbg}");
        assert!(!resp_dbg.contains("MYKEY"), "{resp_dbg}");
        assert!(resp_dbg.contains("body_len: 17"), "{resp_dbg}");
    }

    #[test]
    fn offline_mode_blocks_third_party_but_allows_user_sources() {
        let offline = OfflineFlag::new(true);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let third_party = HttpRequest::get(ProviderId::Tmdb, "https://api.example.test/x");
        let err = execute_request(
            &third_party,
            &offline,
            &limiter,
            RetryConfig::default(),
            &interrupt,
            ok_sleep,
            &timeout_transport,
        )
        .unwrap_err();
        assert_eq!(err, NetError::Offline);

        let user = HttpRequest::get(ProviderId::Custom, "http://nas.local/movie.mkv")
            .user_source()
            .allow_http();
        let resp = execute_request(
            &user,
            &offline,
            &limiter,
            RetryConfig::default(),
            &interrupt,
            ok_sleep,
            &|r| {
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"ok".to_vec(),
                    final_url: r.url.clone(),
                })
            },
        )
        .unwrap();
        assert_eq!(resp.status, 200);

        offline.set_offline(false);
        assert!(!offline.is_offline());
    }

    #[test]
    fn execute_request_retries_idempotent_failures_and_respects_interrupt() {
        let offline = OfflineFlag::new(false);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let calls = AtomicUsize::new(0);
        let req = HttpRequest::get(ProviderId::Custom, "https://api.example.test/item");

        let resp = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 2 },
            &interrupt,
            ok_sleep,
            &|r| {
                let n = calls.fetch_add(1, Ordering::Relaxed);
                assert!(n < 3, "exceeded max attempts");
                match n {
                    0 => Err(NetError::Timeout),
                    1 => Ok(HttpResponse {
                        status: 429,
                        headers: vec![("Retry-After".to_owned(), "1".to_owned())],
                        body: Vec::new(),
                        final_url: r.url.clone(),
                    }),
                    _ => Ok(HttpResponse {
                        status: 200,
                        headers: Vec::new(),
                        body: b"done".to_vec(),
                        final_url: r.url.clone(),
                    }),
                }
            },
        )
        .unwrap();
        assert_eq!(resp.body, b"done");
        assert_eq!(calls.load(Ordering::Relaxed), 3);

        // Exhausted 429 after retries becomes NetError::RateLimited (bounded attempts).
        let rl_calls = AtomicUsize::new(0);
        let err = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 2 },
            &interrupt,
            ok_sleep,
            &|r| {
                let n = rl_calls.fetch_add(1, Ordering::Relaxed);
                assert!(n < 3, "429 retry loop did not terminate");
                Ok(HttpResponse {
                    status: 429,
                    headers: vec![("Retry-After".to_owned(), "4".to_owned())],
                    body: Vec::new(),
                    final_url: r.url.clone(),
                })
            },
        )
        .unwrap_err();
        assert_eq!(rl_calls.load(Ordering::Relaxed), 3);
        assert_eq!(
            err,
            NetError::RateLimited {
                retry_after: Some(Duration::from_secs(4))
            }
        );
    }

    #[test]
    fn execute_request_skips_retry_for_non_retryable_errors_and_posts() {
        let offline = OfflineFlag::new(false);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let req = HttpRequest::get(ProviderId::Custom, "https://api.example.test/item");

        // Non-retryable error (TLS) and non-retryable status (404) return after 1 attempt.
        let tls_calls = AtomicUsize::new(0);
        let tls_err = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 2 },
            &interrupt,
            ok_sleep,
            &|_| {
                let n = tls_calls.fetch_add(1, Ordering::Relaxed);
                assert!(n < 1, "must not retry TLS failure");
                Err(NetError::Tls)
            },
        )
        .unwrap_err();
        assert_eq!(tls_err, NetError::Tls);
        assert_eq!(tls_calls.load(Ordering::Relaxed), 1);

        let timeout_calls = AtomicUsize::new(0);
        let timeout_err = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 1 },
            &interrupt,
            ok_sleep,
            &|_| {
                let n = timeout_calls.fetch_add(1, Ordering::Relaxed);
                assert!(n < 2, "timeout retry loop did not terminate");
                Err(NetError::Timeout)
            },
        )
        .unwrap_err();
        assert_eq!(timeout_err, NetError::Timeout);
        assert_eq!(timeout_calls.load(Ordering::Relaxed), 2);

        // POST is never retried.
        let post_calls = AtomicUsize::new(0);
        let post = HttpRequest::post(ProviderId::Custom, "https://api.example.test/p", vec![1]);
        let post_err = execute_request(
            &post,
            &offline,
            &limiter,
            RetryConfig { max_retries: 3 },
            &interrupt,
            ok_sleep,
            &|_| {
                let n = post_calls.fetch_add(1, Ordering::Relaxed);
                assert!(n < 1, "must not retry POST");
                Err(NetError::Timeout)
            },
        )
        .unwrap_err();
        assert_eq!(post_err, NetError::Timeout);
        assert_eq!(post_calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn offline_answers_before_any_pacing() {
        let offline = OfflineFlag::new(true);
        let limiter = RateLimiter::new();
        // This provider is asked at most once a second, and a wait that begins ends the request as interrupted.
        let request = HttpRequest::get(ProviderId::GitHubReleases, "https://api.example.test/rel");
        let send = || {
            execute_request(
                &request,
                &offline,
                &limiter,
                RetryConfig { max_retries: 0 },
                &Interrupt::new(),
                cancel_sleep,
                &timeout_transport,
            )
        };
        assert_eq!(send(), Err(NetError::Offline));
        assert_eq!(send(), Err(NetError::Offline));
        // Nor was a slot taken: the first request after offline mode waits for nothing.
        offline.set_offline(false);
        assert_eq!(send(), Err(NetError::Timeout));
    }

    #[test]
    fn no_retry_goes_out_after_offline_mode() {
        static SWITCH: OnceLock<OfflineFlag> = OnceLock::new();
        fn goes_offline_while_waiting(_: Duration, _: &Interrupt) -> bool {
            SWITCH.get_or_init(OfflineFlag::default).set_offline(true);
            true
        }
        let offline = SWITCH.get_or_init(OfflineFlag::default);
        let calls = AtomicUsize::new(0);
        let answer = execute_request(
            &HttpRequest::get(ProviderId::Custom, "https://api.example.test/item"),
            offline,
            &RateLimiter::new(),
            RetryConfig::default(),
            &Interrupt::new(),
            goes_offline_while_waiting,
            &|_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(NetError::Timeout)
            },
        );
        assert_eq!(answer, Err(NetError::Offline));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_redirect_is_followed_after_offline_mode() {
        let offline = OfflineFlag::new(false);
        let calls = AtomicUsize::new(0);
        let send = |request: &HttpRequest| {
            offline.set_offline(false);
            calls.store(0, Ordering::SeqCst);
            execute_request(
                request,
                &offline,
                &RateLimiter::new(),
                RetryConfig::default(),
                &Interrupt::new(),
                ok_sleep,
                // Offline mode goes on while the first answer is on the way.
                &|hop| {
                    offline.set_offline(true);
                    let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
                    Ok(HttpResponse {
                        status: if first { 302 } else { 200 },
                        headers: vec![("Location".to_owned(), "/next".to_owned())],
                        body: Vec::new(),
                        final_url: hop.url.clone(),
                    })
                },
            )
            .map(|response| response.status)
        };
        let internet = HttpRequest::get(ProviderId::Custom, "https://api.example.test/item");
        assert_eq!(send(&internet), Err(NetError::Offline));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // A source of the user's own goes on.
        assert_eq!(send(&internet.user_source()), Ok(200));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn execute_request_stops_when_retry_sleep_or_interrupt_triggers() {
        let offline = OfflineFlag::new(false);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let req = HttpRequest::get(ProviderId::Custom, "https://api.example.test/item");

        // Unpaced provider (wait == 0) must not call sleep even when cancel_sleep would abort.
        assert_eq!(
            execute_request(
                &req,
                &offline,
                &limiter,
                RetryConfig { max_retries: 0 },
                &interrupt,
                cancel_sleep,
                &timeout_transport,
            ),
            Err(NetError::Timeout)
        );

        // Sleep cancellation stops retries.
        let cancelled = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 2 },
            &interrupt,
            cancel_sleep,
            &|_| Err(NetError::Timeout),
        )
        .unwrap_err();
        assert_eq!(cancelled, NetError::Interrupted);

        let interrupted_429 = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 2 },
            &interrupt,
            cancel_sleep,
            &|r| {
                Ok(HttpResponse {
                    status: 429,
                    headers: Vec::new(),
                    body: Vec::new(),
                    final_url: r.url.clone(),
                })
            },
        )
        .unwrap_err();
        assert_eq!(interrupted_429, NetError::Interrupted);

        // Pre-triggered interrupt fails immediately.
        let stopped = Interrupt::new();
        stopped.trigger();
        assert_eq!(
            execute_request(
                &req,
                &offline,
                &limiter,
                RetryConfig::default(),
                &stopped,
                ok_sleep,
                &timeout_transport,
            ),
            Err(NetError::Interrupted)
        );
    }

    #[test]
    fn execute_request_rejects_bad_scheme_and_interrupts_pacing_and_redirects() {
        let offline = OfflineFlag::new(false);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let req = HttpRequest::get(ProviderId::Custom, "https://api.example.test/item");

        // Rate-limiter sleep cancellation returns Interrupted.
        let paced = HttpRequest::get(ProviderId::GitHubReleases, "https://api.example.test/rel");
        let _ = execute_request(
            &paced,
            &offline,
            &limiter,
            RetryConfig { max_retries: 0 },
            &interrupt,
            ok_sleep,
            &timeout_transport,
        );
        assert_eq!(
            execute_request(
                &paced,
                &offline,
                &limiter,
                RetryConfig { max_retries: 0 },
                &interrupt,
                cancel_sleep,
                &timeout_transport,
            ),
            Err(NetError::Interrupted)
        );

        // Third-party requests cannot opt into AllowHttp even on an https URL.
        let insecure_opt_in =
            HttpRequest::get(ProviderId::Tmdb, "https://api.example.test/x").allow_http();
        assert_eq!(
            execute_request(
                &insecure_opt_in,
                &offline,
                &limiter,
                RetryConfig { max_retries: 0 },
                &interrupt,
                ok_sleep,
                &timeout_transport,
            ),
            Err(NetError::SchemeRejected)
        );

        // Disallowed scheme fails before transport.
        let bad_scheme = HttpRequest::get(ProviderId::Tmdb, "http://api.example.test/insecure");
        assert_eq!(
            execute_request(
                &bad_scheme,
                &offline,
                &limiter,
                RetryConfig { max_retries: 0 },
                &interrupt,
                ok_sleep,
                &timeout_transport,
            ),
            Err(NetError::SchemeRejected)
        );

        // Interrupt triggered mid-redirect aborts before the next hop.
        let mid_stop = Interrupt::new();
        let mid_err = follow_redirects(&req, &OfflineFlag::default(), &mid_stop, &|hop| {
            mid_stop.trigger();
            Ok(HttpResponse {
                status: 302,
                headers: vec![("Location".to_owned(), "/next".to_owned())],
                body: Vec::new(),
                final_url: hop.url.clone(),
            })
        })
        .unwrap_err();
        assert_eq!(mid_err, NetError::Interrupted);
    }

    #[test]
    fn follow_redirects_strips_sensitive_headers_switches_303_and_caps_hops() {
        let interrupt = Interrupt::new();
        let req = HttpRequest::post(
            ProviderId::Custom,
            "https://api.example.test/start",
            b"payload".to_vec(),
        )
        .with_header("Authorization", "Bearer secret")
        .with_header("Cookie", "sid=123")
        .with_header("Proxy-Authorization", "Basic abc")
        .with_header("Api-Key", "KEY1")
        .with_header("X-Api-Key", "KEY2")
        .with_header("Content-Type", "application/json")
        .with_header("Content-Length", "7")
        .with_header("Content-Encoding", "gzip")
        .with_header("Content-Language", "en")
        .with_header("Content-Location", "/a")
        .with_header("Transfer-Encoding", "chunked")
        .with_header("Accept", "application/json");

        let resp = follow_redirects(&req, &OfflineFlag::default(), &interrupt, &|hop| {
            if hop.url.ends_with("/start") {
                Ok(HttpResponse {
                    status: 303,
                    headers: vec![(
                        "Location".to_owned(),
                        "https://cdn.example.test/final".to_owned(),
                    )],
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            } else {
                assert_eq!(hop.method, Method::Get);
                assert_eq!(hop.body, None);
                assert_eq!(
                    hop.headers,
                    vec![("Accept".to_owned(), "application/json".to_owned())]
                );
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"ok".to_vec(),
                    final_url: hop.url.clone(),
                })
            }
        })
        .unwrap();
        assert_eq!(resp.final_url, "https://cdn.example.test/final");

        // HEAD -> 303 preserves HEAD and drops payload headers.
        let head_req = HttpRequest::head(ProviderId::Custom, "https://api.example.test/head")
            .with_header("Content-Length", "0");
        let _ = follow_redirects(&head_req, &OfflineFlag::default(), &interrupt, &|hop| {
            if hop.url.ends_with("/head") {
                Ok(HttpResponse {
                    status: 303,
                    headers: vec![("Location".to_owned(), "/dest".to_owned())],
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            } else {
                assert_eq!(hop.method, Method::Head);
                assert!(hop.headers.is_empty());
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            }
        })
        .unwrap();

        // POST -> 302 rewrites to GET and drops payload headers.
        let _ = follow_redirects(&req, &OfflineFlag::default(), &interrupt, &|hop| {
            if hop.url.ends_with("/start") {
                Ok(HttpResponse {
                    status: 302,
                    headers: vec![("Location".to_owned(), "/moved".to_owned())],
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            } else {
                assert_eq!(hop.method, Method::Get);
                assert_eq!(hop.body, None);
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            }
        })
        .unwrap();
    }

    #[test]
    fn follow_redirects_handles_missing_location_downgrade_and_hop_cap() {
        let interrupt = Interrupt::new();
        let req = HttpRequest::post(
            ProviderId::Custom,
            "https://api.example.test/start",
            b"payload".to_vec(),
        );

        // POST -> 307 preserves Method::Post and the request body.
        let post_307 = HttpRequest::post(
            ProviderId::Custom,
            "https://api.example.test/start",
            b"payload".to_vec(),
        );
        let _ = follow_redirects(&post_307, &OfflineFlag::default(), &interrupt, &|hop| {
            if hop.url.ends_with("/start") {
                Ok(HttpResponse {
                    status: 307,
                    headers: vec![("Location".to_owned(), "/keep".to_owned())],
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            } else {
                assert_eq!(hop.method, Method::Post);
                assert_eq!(hop.body.as_deref(), Some(b"payload".as_slice()));
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: Vec::new(),
                    final_url: hop.url.clone(),
                })
            }
        })
        .unwrap();

        // Redirect without Location returns the response as-is.
        let no_loc = follow_redirects(&req, &OfflineFlag::default(), &interrupt, &|hop| {
            Ok(HttpResponse {
                status: 302,
                headers: Vec::new(),
                body: Vec::new(),
                final_url: hop.url.clone(),
            })
        })
        .unwrap();
        assert_eq!(no_loc.status, 302);

        // HTTPS -> HTTP downgrade redirect fails with RedirectDowngrade.
        let downgrade_err = follow_redirects(&req, &OfflineFlag::default(), &interrupt, &|hop| {
            Ok(HttpResponse {
                status: 302,
                headers: vec![(
                    "Location".to_owned(),
                    "http://api.example.test/plain".to_owned(),
                )],
                body: Vec::new(),
                final_url: hop.url.clone(),
            })
        })
        .unwrap_err();
        assert_eq!(downgrade_err, NetError::RedirectDowngrade);

        // Redirect loop hits MAX_REDIRECTS.
        let loop_calls = AtomicUsize::new(0);
        let loop_err = follow_redirects(&req, &OfflineFlag::default(), &interrupt, &|hop| {
            let n = loop_calls.fetch_add(1, Ordering::Relaxed);
            assert!(n <= MAX_REDIRECTS as usize, "redirect loop exceeded cap");
            Ok(HttpResponse {
                status: 302,
                headers: vec![("Location".to_owned(), "/loop".to_owned())],
                body: Vec::new(),
                final_url: hop.url.clone(),
            })
        })
        .unwrap_err();
        assert_eq!(loop_err, NetError::TooManyRedirects);
        assert_eq!(
            loop_calls.load(Ordering::Relaxed),
            MAX_REDIRECTS as usize + 1
        );
    }

    #[test]
    fn read_bounded_accepts_exact_limit_and_rejects_one_byte_over() {
        struct BrokenReader;
        impl Read for BrokenReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
            }
        }

        struct TimeoutReader;
        impl Read for TimeoutReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other(ureq::Error::Timeout(
                    ureq::Timeout::RecvBody,
                )))
            }
        }
        struct TlsReader;
        impl Read for TlsReader {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    rustls::Error::General("bad cert".to_owned()),
                ))
            }
        }

        let exact = read_bounded(&mut b"12345".as_slice(), 5).unwrap();
        assert_eq!(exact, b"12345");
        assert_eq!(
            read_bounded(&mut b"123456".as_slice(), 5),
            Err(NetError::BodyTooLarge { limit: 5 })
        );
        assert_eq!(
            read_bounded(&mut BrokenReader, 5),
            Err(NetError::Transport("read io: BrokenPipe".to_owned()))
        );
        assert_eq!(read_bounded(&mut TimeoutReader, 5), Err(NetError::Timeout));
        assert_eq!(read_bounded(&mut TlsReader, 5), Err(NetError::Tls));
    }

    #[test]
    fn interruptible_sleep_finishes_or_cancels() {
        assert_eq!(sleep_step(Duration::ZERO), None);
        assert_eq!(
            sleep_step(Duration::from_millis(10)),
            Some(Duration::from_millis(10))
        );
        assert_eq!(
            sleep_step(Duration::from_secs(1)),
            Some(Duration::from_millis(25))
        );

        let interrupt = Interrupt::new();
        let started = Instant::now();
        assert!(interruptible_sleep(Duration::from_millis(40), &interrupt));
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(interruptible_sleep(Duration::ZERO, &interrupt));
        interrupt.trigger();
        assert!(!interruptible_sleep(Duration::from_secs(10), &interrupt));
    }

    #[test]
    fn tracing_debug_redacts_query_strings_and_api_keys() {
        use std::sync::{Mutex, OnceLock};
        use tracing::field::{Field, Visit};
        use tracing::span::{Attributes, Id, Record};
        use tracing::{Event, Metadata, Subscriber};

        struct CaptureVisitor<'a>(&'a mut String);
        impl Visit for CaptureVisitor<'_> {
            fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
                use fmt::Write as _;
                let _ = write!(self.0, " {}={value:?}", field.name());
            }
        }
        struct CaptureSubscriber(&'static Mutex<String>);
        impl Subscriber for CaptureSubscriber {
            fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
                true
            }
            fn new_span(&self, _span: &Attributes<'_>) -> Id {
                Id::from_u64(1)
            }
            fn record(&self, _span: &Id, _values: &Record<'_>) {}
            fn record_follows_from(&self, _span: &Id, _follows: &Id) {}
            fn event(&self, event: &Event<'_>) {
                let mut buf = self.0.lock().unwrap();
                event.record(&mut CaptureVisitor(&mut buf));
            }
            fn enter(&self, _span: &Id) {}
            fn exit(&self, _span: &Id) {}
        }

        static CAPTURED: OnceLock<&'static Mutex<String>> = OnceLock::new();
        let captured = *CAPTURED.get_or_init(|| {
            let buf: &'static Mutex<String> = Box::leak(Box::new(Mutex::new(String::new())));
            // Install once for the koma-net unit-test binary so parallel tests never race the callsite cache.
            let _ = tracing::subscriber::set_global_default(CaptureSubscriber(buf));
            buf
        });

        let req = HttpRequest::get(
            ProviderId::Tmdb,
            "https://api.themoviedb.org/3/search/movie?api_key=TOPSECRETKEY&query=PrivateFilm",
        );
        let offline = OfflineFlag::new(false);
        let limiter = RateLimiter::new();
        let interrupt = Interrupt::new();
        let span = tracing::debug_span!("req", tag = tracing::field::Empty);
        let _entered = span.enter();
        span.record("tag", "test");
        span.follows_from(span.id());
        let _ = execute_request(
            &req,
            &offline,
            &limiter,
            RetryConfig { max_retries: 0 },
            &interrupt,
            ok_sleep,
            &timeout_transport,
        );
        let logged = captured.lock().unwrap().clone();
        assert!(logged.contains("api.themoviedb.org"), "{logged}");
        assert!(!logged.contains("TOPSECRETKEY"), "{logged}");
        assert!(!logged.contains("PrivateFilm"), "{logged}");
    }

    fn request_complete(req: &[u8], body_len: usize) -> bool {
        req.windows(4)
            .position(|w| w == b"\r\n\r\n")
            .is_some_and(|end| req.len() >= end + 4 + body_len)
    }

    #[test]
    fn net_client_works_against_loopback_http_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for idx in 0..6 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                // Request 3 is `POST /p` with the 2-byte body `b"hi"`.
                let expected_body = usize::from(idx == 3) * 2;
                let mut req = Vec::new();
                let mut chunk = [0u8; 256];
                while !request_complete(&req, expected_body) {
                    let n = stream.read(&mut chunk).unwrap();
                    assert!(n > 0, "unexpected EOF while reading request {idx}");
                    req.extend_from_slice(&chunk[..n]);
                }
                let response = match idx {
                    0 => {
                        "HTTP/1.1 302 Found\r\nLocation: /ok\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789"
                    }
                    1 => {
                        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Test: yes\r\nConnection: close\r\n\r\nhello"
                    }
                    2 => "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    3 => {
                        "HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\ntoolarge"
                    }
                    4 => {
                        "HTTP/1.1 302 Found\r\nContent-Length: 5\r\nConnection: close\r\n\r\nnoloc"
                    }
                    _ => "NOT_HTTP\r\n\r\n",
                };
                stream.write_all(response.as_bytes()).unwrap();
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let _ = std::io::copy(&mut stream, &mut std::io::sink());
            }
        });

        let offline_client = NetClient::new(OfflineFlag::new(true));
        assert!(offline_client.offline_flag().is_offline());
        assert!(format!("{offline_client:?}").contains("offline: true"));
        let client =
            NetClient::new(OfflineFlag::new(false)).with_retry(RetryConfig { max_retries: 0 });
        assert!(!client.offline_flag().is_offline());
        let interrupt = Interrupt::new();

        // Redirect response body (10 bytes) exceeds max_bytes (5) yet is skipped cleanly.
        let get = HttpRequest::get(ProviderId::Custom, format!("http://{addr}/start"))
            .user_source()
            .allow_http()
            .with_max_bytes(5)
            .with_header("X-Custom", "1");
        let resp = client.send(&get, &interrupt).unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, b"hello");
        assert_eq!(resp.header("x-test"), Some("yes"));
        assert_eq!(resp.final_url, format!("http://{addr}/ok"));

        let head = HttpRequest::head(ProviderId::Custom, format!("http://{addr}/h"))
            .user_source()
            .allow_http()
            .with_header("X-Custom", "1");
        assert_eq!(client.send(&head, &interrupt).unwrap().status, 200);

        let too_big = HttpRequest::post(
            ProviderId::Custom,
            format!("http://{addr}/p"),
            b"hi".to_vec(),
        )
        .user_source()
        .allow_http()
        .with_header("X-Custom", "1")
        .with_max_bytes(4);
        assert_eq!(
            client.send(&too_big, &interrupt),
            Err(NetError::BodyTooLarge { limit: 4 })
        );

        let no_loc = HttpRequest::get(ProviderId::Custom, format!("http://{addr}/noloc"))
            .user_source()
            .allow_http();
        let no_loc_resp = client.send(&no_loc, &interrupt).unwrap();
        assert_eq!(no_loc_resp.status, 302);
        assert_eq!(no_loc_resp.body, b"noloc");

        let proto = HttpRequest::get(ProviderId::Custom, format!("http://{addr}/bad"))
            .user_source()
            .allow_http();
        assert_eq!(
            client.send(&proto, &interrupt),
            Err(NetError::Protocol("protocol error".to_owned()))
        );

        handle.join().unwrap();
    }

    #[test]
    fn error_mapping_and_fake_client_behave_safely() {
        assert_eq!(
            map_ureq_error(ureq::Error::Timeout(ureq::Timeout::Connect)),
            NetError::Timeout
        );
        assert_eq!(map_ureq_error(ureq::Error::Tls("bad")), NetError::Tls);
        assert_eq!(
            map_ureq_error(ureq::Error::Rustls(rustls::Error::General(
                "bad cert".to_owned()
            ))),
            NetError::Tls
        );
        assert_eq!(map_ureq_error(ureq::Error::TlsRequired), NetError::Tls);
        assert_eq!(
            map_ureq_error(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                rustls::Error::General("alert".to_owned())
            ))),
            NetError::Tls
        );
        assert_eq!(
            map_ureq_error(ureq::Error::Io(std::io::Error::from(
                std::io::ErrorKind::TimedOut
            ))),
            NetError::Timeout
        );
        assert_eq!(
            map_ureq_error(ureq::Error::HostNotFound),
            NetError::Transport("host not found".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::ConnectProxyFailed("down".to_owned())),
            NetError::Transport("proxy connection failed".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::InvalidProxyUrl),
            NetError::Protocol("invalid proxy url".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::ConnectionFailed),
            NetError::Transport("connection failed".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::Io(std::io::Error::from(
                std::io::ErrorKind::ConnectionReset
            ))),
            NetError::Transport("io: ConnectionReset".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::BadUri("secret".to_owned())),
            NetError::Protocol("invalid uri".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::LargeResponseHeader(10, 5)),
            NetError::Protocol("response header too large".to_owned())
        );
        assert_eq!(
            map_ureq_error(ureq::Error::TooManyRedirects),
            NetError::Protocol("request failed".to_owned())
        );
        assert!(!is_retryable_error(&NetError::Protocol("x".to_owned())));

        let fake = crate::fake::FakeHttpClient::new();
        let interrupt = Interrupt::new();
        fake.push_ok("https://example.test", b"ok".as_slice());
        let req = HttpRequest::get(ProviderId::Custom, "https://example.test");
        assert_eq!(fake.send(&req, &interrupt).unwrap().body, b"ok");
        assert_eq!(fake.requests().len(), 1);
        assert_eq!(
            fake.send(&req, &interrupt),
            Err(NetError::Transport("no scripted response".to_owned()))
        );
        interrupt.trigger();
        assert_eq!(fake.send(&req, &interrupt), Err(NetError::Interrupted));
    }

    #[test]
    fn in_flight_request_stops_promptly_on_interrupt() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (accepted_tx, accepted_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = accepted_tx.send(());
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
            let _ = stream.shutdown(std::net::Shutdown::Both);
        });

        let interrupt = Interrupt::new();
        let trigger_flag = interrupt.clone();
        let trigger = thread::spawn(move || {
            accepted_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            trigger_flag.trigger();
        });

        let client =
            NetClient::new(OfflineFlag::new(false)).with_retry(RetryConfig { max_retries: 0 });
        let req = HttpRequest::get(ProviderId::Custom, format!("http://{addr}/slow"))
            .user_source()
            .allow_http();
        let start = Instant::now();
        let result = client.send(&req, &interrupt);
        let elapsed = start.elapsed();

        let _ = release_tx.send(());
        trigger.join().unwrap();
        server.join().unwrap();

        assert_eq!(result, Err(NetError::Interrupted));
        assert!(elapsed < Duration::from_secs(1), "took {elapsed:?}");
    }

    #[test]
    fn run_interruptible_handles_pre_triggered_slow_ok_spawn_error_and_panic() {
        fn fail_spawn(_: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
            Err(std::io::Error::from(std::io::ErrorKind::WouldBlock))
        }
        fn offline_work() -> Result<HttpResponse, NetError> {
            Err(NetError::Offline)
        }

        // Returns Interrupted rather than fail_spawn's Transport error, proving spawn was not called.
        let triggered = Interrupt::new();
        triggered.trigger();
        let res = run_interruptible(&triggered, fail_spawn, Box::new(offline_work));
        assert_eq!(res, Err(NetError::Interrupted));

        let clear = Interrupt::new();
        assert_eq!(
            run_interruptible(&clear, spawn_helper, Box::new(offline_work)),
            Err(NetError::Offline)
        );
        let res = run_interruptible(
            &clear,
            spawn_helper,
            Box::new(|| {
                thread::sleep(Duration::from_millis(65));
                Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"slow".to_vec(),
                    final_url: "https://example.test".to_owned(),
                })
            }),
        );
        assert_eq!(res.unwrap().body, b"slow");

        let res = run_interruptible(&clear, fail_spawn, Box::new(offline_work));
        assert_eq!(
            res,
            Err(NetError::Transport("spawn: WouldBlock".to_owned()))
        );

        let res = run_interruptible(
            &clear,
            spawn_helper,
            Box::new(|| panic!("boom in helper thread")),
        );
        assert_eq!(
            res,
            Err(NetError::Transport("request thread stopped".to_owned()))
        );
    }
}
