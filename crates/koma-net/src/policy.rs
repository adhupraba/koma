//! Request policy constants, URL and redirect validation, and retry timing (ADR-0026, ADR-0029).

use std::time::Duration;

use url::Url;

use crate::client::NetError;

/// TCP/TLS connect timeout (ADR-0029).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Response header read timeout (ADR-0029).
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Maximum number of HTTP redirects followed per request.
pub const MAX_REDIRECTS: u32 = 10;

/// Default maximum response size for JSON and text payloads (ADR-0026).
pub const MAX_JSON_BYTES: u64 = 8 * 1024 * 1024;

/// Maximum response size for artwork image downloads (ADR-0026).
pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

/// Initial exponential backoff delay before retrying a failed idempotent request.
pub const INITIAL_RETRY_DELAY: Duration = Duration::from_millis(500);

/// Maximum exponential backoff delay without a `Retry-After` header.
pub const MAX_BACKOFF_DELAY: Duration = Duration::from_secs(30);

/// Hard cap applied to `Retry-After` delays so a hostile server cannot stall a worker indefinitely.
pub const MAX_RETRY_DELAY: Duration = Duration::from_mins(1);

/// Which URL schemes are permitted for a request (ADR-0029).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SchemePolicy {
    /// Only `https` is accepted (required for third-party internet services).
    #[default]
    HttpsOnly,
    /// Both `https` and `http` are accepted (for user-configured local/LAN sources only).
    AllowHttp,
}

/// HTTP request method supported by `koma-net`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// `GET` (idempotent; eligible for automatic retries).
    Get,
    /// `HEAD` (idempotent; eligible for automatic retries).
    Head,
    /// `POST` (not idempotent; never retried automatically).
    Post,
}

impl Method {
    /// Returns `true` when this method is idempotent and may be retried automatically (ADR-0029).
    #[must_use]
    pub const fn is_idempotent(self) -> bool {
        matches!(self, Self::Get | Self::Head)
    }
}

/// Service identifier used for per-provider rate limiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProviderId {
    /// The Movie Database (API and image CDN).
    Tmdb,
    /// Fanart.tv artwork API.
    Fanart,
    /// `OpenSubtitles` REST API.
    OpenSubtitles,
    /// `MDBList` ratings API.
    MdbList,
    /// GitHub Releases update check.
    GitHubReleases,
    /// Any other host or user-configured source.
    Custom,
}

impl ProviderId {
    /// Default minimum interval between consecutive requests to this provider.
    #[must_use]
    pub const fn default_min_interval(self) -> Duration {
        match self {
            Self::Tmdb => Duration::from_millis(25),
            Self::Fanart => Duration::from_millis(50),
            Self::MdbList => Duration::from_millis(100),
            Self::OpenSubtitles => Duration::from_millis(250),
            Self::GitHubReleases => Duration::from_secs(1),
            Self::Custom => Duration::ZERO,
        }
    }
}

/// Validated redirect target returned by [`resolve_redirect`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedirectTarget {
    /// Absolute next URL to request.
    pub url: String,
    /// Whether `Authorization`, `Cookie` and `Proxy-Authorization` must be removed before following.
    pub strip_sensitive_headers: bool,
}

/// Builds a descriptive `User-Agent` containing only the application version and OS (no user identifiers).
#[must_use]
pub fn user_agent(version: &str, os: &str) -> String {
    format!("Koma/{version} ({os})")
}

/// Validates that `raw_url` is an absolute `http` or `https` URL with a host and satisfies `policy`.
///
/// # Errors
/// Returns [`NetError::InvalidUrl`] when parsing fails or the host is missing, and [`NetError::SchemeRejected`]
/// when the scheme is forbidden by `policy`.
pub fn validate_url(raw_url: &str, policy: SchemePolicy) -> Result<Url, NetError> {
    let parsed = Url::parse(raw_url).map_err(|_| NetError::InvalidUrl)?;
    if parsed.host_str().is_none() {
        return Err(NetError::InvalidUrl);
    }
    match (parsed.scheme(), policy) {
        ("https", _) | ("http", SchemePolicy::AllowHttp) => Ok(parsed),
        _ => Err(NetError::SchemeRejected),
    }
}

/// Resolves a redirect `Location` relative to `current_url` and checks downgrade and scheme rules (ADR-0029).
///
/// # Errors
/// Returns [`NetError::InvalidUrl`] for malformed URLs, [`NetError::RedirectDowngrade`] for `https` -> `http`,
/// and [`NetError::SchemeRejected`] for any disallowed scheme.
pub fn resolve_redirect(
    current_url: &str,
    location: &str,
    policy: SchemePolicy,
) -> Result<RedirectTarget, NetError> {
    let current = Url::parse(current_url).map_err(|_| NetError::InvalidUrl)?;
    let next = current.join(location).map_err(|_| NetError::InvalidUrl)?;
    if next.host_str().is_none() {
        return Err(NetError::InvalidUrl);
    }
    if current.scheme() == "https" && next.scheme() == "http" {
        return Err(NetError::RedirectDowngrade);
    }
    match (next.scheme(), policy) {
        ("https", _) | ("http", SchemePolicy::AllowHttp) => {}
        _ => return Err(NetError::SchemeRejected),
    }
    let same_origin = current.scheme() == next.scheme()
        && current.host_str() == next.host_str()
        && current.port_or_known_default() == next.port_or_known_default();
    Ok(RedirectTarget {
        url: next.to_string(),
        strip_sensitive_headers: !same_origin,
    })
}

/// Returns `true` when an HTTP status code represents a transient failure eligible for retry.
#[must_use]
pub const fn is_retryable_status(code: u16) -> bool {
    matches!(code, 429 | 502 | 503 | 504)
}

/// Returns `true` when `status` is an HTTP redirect whose `Location` header should be followed.
#[must_use]
pub const fn is_redirect_status(code: u16) -> bool {
    matches!(code, 301 | 302 | 303 | 307 | 308)
}

/// Parses a `Retry-After` header in delta-seconds form, capped at [`MAX_RETRY_DELAY`].
/// HTTP-date values return `None` and fall back to exponential backoff.
#[must_use]
pub fn parse_retry_after(value: &str) -> Option<Duration> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = trimmed.parse::<u64>().unwrap_or(u64::MAX);
    Some(Duration::from_secs(secs).min(MAX_RETRY_DELAY))
}

/// Computes the retry delay for `attempt` (0-based), honoring `retry_after` when larger than the backoff.
#[must_use]
pub fn retry_delay(attempt: u32, retry_after: Option<Duration>) -> Duration {
    let base_ms = u64::try_from(INITIAL_RETRY_DELAY.as_millis()).unwrap_or(500);
    let backoff = 1u64
        .checked_shl(attempt)
        .and_then(|mult| base_ms.checked_mul(mult))
        .map_or(MAX_BACKOFF_DELAY, |ms| {
            Duration::from_millis(ms).min(MAX_BACKOFF_DELAY)
        });
    match retry_after {
        Some(server_delay) => server_delay.min(MAX_RETRY_DELAY).max(backoff),
        None => backoff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_limit_constants_match_adr_0026() {
        assert_eq!(MAX_JSON_BYTES, 8_388_608);
        assert_eq!(MAX_IMAGE_BYTES, 33_554_432);
    }

    #[test]
    fn method_idempotency_matches_http_semantics() {
        assert!(Method::Get.is_idempotent());
        assert!(Method::Head.is_idempotent());
        assert!(!Method::Post.is_idempotent());
    }

    #[test]
    fn provider_intervals_are_ordered_and_bounded() {
        assert_eq!(
            ProviderId::Tmdb.default_min_interval(),
            Duration::from_millis(25)
        );
        assert_eq!(
            ProviderId::Fanart.default_min_interval(),
            Duration::from_millis(50)
        );
        assert_eq!(
            ProviderId::MdbList.default_min_interval(),
            Duration::from_millis(100)
        );
        assert_eq!(
            ProviderId::OpenSubtitles.default_min_interval(),
            Duration::from_millis(250)
        );
        assert_eq!(
            ProviderId::GitHubReleases.default_min_interval(),
            Duration::from_secs(1)
        );
        assert_eq!(ProviderId::Custom.default_min_interval(), Duration::ZERO);
    }

    #[test]
    fn user_agent_contains_version_and_os_only() {
        assert_eq!(user_agent("0.1.0", "linux"), "Koma/0.1.0 (linux)");
    }

    #[test]
    fn validate_url_enforces_scheme_policy_and_host() {
        assert!(validate_url("https://api.example.test/path", SchemePolicy::HttpsOnly).is_ok());
        assert_eq!(
            validate_url("http://api.example.test/path", SchemePolicy::HttpsOnly),
            Err(NetError::SchemeRejected)
        );
        assert!(validate_url("http://127.0.0.1:8080/video", SchemePolicy::AllowHttp).is_ok());
        assert_eq!(
            validate_url("ftp://files.example.test/a", SchemePolicy::AllowHttp),
            Err(NetError::SchemeRejected)
        );
        assert_eq!(
            validate_url("file:///tmp/test.mkv", SchemePolicy::AllowHttp),
            Err(NetError::InvalidUrl)
        );
        assert_eq!(
            validate_url("not a url", SchemePolicy::AllowHttp),
            Err(NetError::InvalidUrl)
        );
    }

    #[test]
    fn resolve_redirect_blocks_downgrades_and_disallowed_schemes() {
        assert_eq!(
            resolve_redirect(
                "https://api.example.test/a",
                "http://api.example.test/b",
                SchemePolicy::AllowHttp
            ),
            Err(NetError::RedirectDowngrade)
        );
        assert_eq!(
            resolve_redirect(
                "https://api.example.test/a",
                "ftp://api.example.test/b",
                SchemePolicy::AllowHttp
            ),
            Err(NetError::SchemeRejected)
        );
        assert_eq!(
            resolve_redirect(
                "http://nas.local/a",
                "http://nas.local/b",
                SchemePolicy::HttpsOnly
            ),
            Err(NetError::SchemeRejected)
        );
        assert_eq!(
            resolve_redirect("not-a-url", "/b", SchemePolicy::AllowHttp),
            Err(NetError::InvalidUrl)
        );
        assert_eq!(
            resolve_redirect(
                "https://api.example.test/a",
                "http://[",
                SchemePolicy::AllowHttp
            ),
            Err(NetError::InvalidUrl)
        );
        assert_eq!(
            resolve_redirect(
                "https://api.example.test/a",
                "file:///etc/passwd",
                SchemePolicy::AllowHttp
            ),
            Err(NetError::InvalidUrl)
        );
    }

    #[test]
    fn resolve_redirect_tracks_origin_changes_and_relative_paths() {
        let same = resolve_redirect(
            "https://api.example.test/v1/a",
            "/v2/b",
            SchemePolicy::HttpsOnly,
        )
        .unwrap();
        assert_eq!(same.url, "https://api.example.test/v2/b");
        assert!(!same.strip_sensitive_headers);

        let default_port = resolve_redirect(
            "https://api.example.test/a",
            "https://api.example.test:443/b",
            SchemePolicy::HttpsOnly,
        )
        .unwrap();
        assert!(!default_port.strip_sensitive_headers);

        let other_host = resolve_redirect(
            "https://api.example.test/a",
            "https://cdn.example.test/b",
            SchemePolicy::HttpsOnly,
        )
        .unwrap();
        assert!(other_host.strip_sensitive_headers);

        let other_port = resolve_redirect(
            "https://api.example.test/a",
            "https://api.example.test:8443/b",
            SchemePolicy::HttpsOnly,
        )
        .unwrap();
        assert!(other_port.strip_sensitive_headers);

        let upgrade = resolve_redirect(
            "http://nas.local/a",
            "https://nas.local/b",
            SchemePolicy::AllowHttp,
        )
        .unwrap();
        assert!(upgrade.strip_sensitive_headers);
    }

    #[test]
    fn status_classifiers_match_expected_codes() {
        for code in [429, 502, 503, 504] {
            assert!(is_retryable_status(code), "status {code}");
        }
        for code in [200, 400, 401, 403, 404, 500] {
            assert!(!is_retryable_status(code), "status {code}");
        }
        for code in [301, 302, 303, 307, 308] {
            assert!(is_redirect_status(code), "status {code}");
        }
        for code in [200, 300, 304, 404] {
            assert!(!is_redirect_status(code), "status {code}");
        }
    }

    #[test]
    fn retry_after_and_backoff_are_capped() {
        assert_eq!(parse_retry_after(""), None);
        assert_eq!(parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
        assert_eq!(parse_retry_after("-5"), None);
        assert_eq!(parse_retry_after(" 12 "), Some(Duration::from_secs(12)));
        assert_eq!(parse_retry_after("999999"), Some(MAX_RETRY_DELAY));
        assert_eq!(
            parse_retry_after("999999999999999999999999999999"),
            Some(MAX_RETRY_DELAY)
        );

        assert_eq!(retry_delay(0, None), Duration::from_millis(500));
        assert_eq!(retry_delay(1, None), Duration::from_secs(1));
        assert_eq!(retry_delay(2, None), Duration::from_secs(2));
        assert_eq!(retry_delay(10, None), MAX_BACKOFF_DELAY);
        assert_eq!(retry_delay(u32::MAX, None), MAX_BACKOFF_DELAY);
        assert_eq!(
            retry_delay(0, Some(Duration::from_secs(5))),
            Duration::from_secs(5)
        );
        assert_eq!(
            retry_delay(2, Some(Duration::from_secs(1))),
            Duration::from_secs(2)
        );
        assert_eq!(
            retry_delay(0, Some(Duration::from_secs(999))),
            MAX_RETRY_DELAY
        );
    }
}
