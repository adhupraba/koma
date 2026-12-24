//! Koma's HTTP client: operating-system TLS verification, scheme and redirect policy, offline mode,
//! per-provider rate limiting, retries, disk caching and redacted logging (ADR-0026, ADR-0028, ADR-0029, ADR-0065).
#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod cache;
pub mod client;
#[cfg(any(test, feature = "fakes"))]
pub mod fake;
pub mod policy;
pub mod rate_limit;
pub mod redact;

pub use cache::{CacheError, CachedEntry, DiskCache};
pub use client::{
    HttpClient, HttpRequest, HttpResponse, NetClient, NetError, OfflineFlag, RetryConfig,
};
pub use policy::{
    CONNECT_TIMEOUT, INITIAL_RETRY_DELAY, MAX_BACKOFF_DELAY, MAX_IMAGE_BYTES, MAX_JSON_BYTES,
    MAX_REDIRECTS, MAX_RETRY_DELAY, Method, ProviderId, READ_TIMEOUT, RedirectTarget, SchemePolicy,
    is_redirect_status, is_retryable_status, parse_retry_after, resolve_redirect, retry_delay,
    user_agent, validate_url,
};
pub use rate_limit::RateLimiter;
pub use redact::{redact_url, redact_user_url, short_hash};
