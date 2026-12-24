//! URL and string redaction helpers (ADR-0028).

use sha2::{Digest, Sha256};
use url::Url;

const HEX: &[u8; 16] = b"0123456789abcdef";

/// Encodes `bytes` as lowercase hexadecimal without fallible formatting branches.
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

/// Returns the first 8 lowercase hexadecimal characters of the SHA-256 hash of `input`.
#[must_use]
pub fn short_hash(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    hex_lower(&digest[..4])
}

/// Formats `raw_url` safely for logs and errors: keeps only scheme, host and optional port, followed by a short
/// SHA-256 hash of the full URL. Userinfo, path text, query strings (which may hold API keys or titles) and
/// fragments are never emitted. Use [`redact_user_url`] for user-configured server addresses (ADR-0028).
#[must_use]
pub fn redact_url(raw_url: &str) -> String {
    let hash = short_hash(raw_url);
    let Ok(parsed) = Url::parse(raw_url) else {
        return format!("invalid-url#{hash}");
    };
    let Some(host) = parsed.host_str() else {
        return format!("{}#<no-host>#{hash}", parsed.scheme());
    };
    match parsed.port() {
        Some(port) => format!("{}://{host}:{port}#{hash}", parsed.scheme()),
        None => format!("{}://{host}#{hash}", parsed.scheme()),
    }
}

/// Formats a user-source URL with the host and port removed as well, emitting only `<scheme>#<hash>` or
/// `invalid-url#<hash>` so personal server addresses never reach logs or errors (ADR-0028).
#[must_use]
pub fn redact_user_url(raw_url: &str) -> String {
    let hash = short_hash(raw_url);
    let Ok(parsed) = Url::parse(raw_url) else {
        return format!("invalid-url#{hash}");
    };
    format!("{}#{hash}", parsed.scheme())
}

/// Redacts `raw_url`, keeping the host for third-party public services and stripping it for user sources.
pub(crate) fn redact_for_request(raw_url: &str, is_third_party: bool) -> String {
    if is_third_party {
        redact_url(raw_url)
    } else {
        redact_user_url(raw_url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_hash_is_stable_eight_lowercase_hex_chars() {
        let first = short_hash("https://api.themoviedb.org/3/search/movie?api_key=secret");
        let second = short_hash("https://api.themoviedb.org/3/search/movie?api_key=secret");
        let other = short_hash("https://api.themoviedb.org/3/search/movie?api_key=other");
        assert_eq!(first, second);
        assert_ne!(first, other);
        assert_eq!(first.len(), 8);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(first, first.to_ascii_lowercase());
    }

    #[test]
    fn redact_url_strips_userinfo_path_query_and_fragment() {
        let raw = "https://alice:hunter2@api.example.test:8443/v3/search/Secret+Film?api_key=TOPSECRET#frag";
        let redacted = redact_url(raw);
        assert!(redacted.starts_with("https://api.example.test:8443#"));
        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("hunter2"));
        assert!(!redacted.contains("Secret"));
        assert!(!redacted.contains("TOPSECRET"));
        assert!(!redacted.contains("frag"));
        assert!(!redacted.contains("/v3/"));
    }

    #[test]
    fn redact_url_omits_default_port_and_handles_missing_host_or_invalid_url() {
        let default_port = redact_url("https://api.example.test:443/path?k=v");
        assert!(default_port.starts_with("https://api.example.test#"));
        assert!(!default_port.contains(":443"));

        let no_host = redact_url("file:///home/user/movie.mkv");
        assert!(no_host.starts_with("file#<no-host>#"));
        assert!(!no_host.contains("movie"));

        let invalid = redact_url("not a url with secret=123");
        assert!(invalid.starts_with("invalid-url#"));
        assert!(!invalid.contains("secret"));

        let user = redact_user_url("http://secret-nas.local:8096/library/item?token=XYZ");
        assert!(user.starts_with("http#"));
        assert!(!user.contains("secret-nas"));
        assert!(!user.contains("8096"));
        assert!(!user.contains("XYZ"));
        assert!(redact_user_url("not-a-url").starts_with("invalid-url#"));
        assert!(
            redact_for_request("https://api.example.test/x", true).contains("api.example.test")
        );
        assert!(!redact_for_request("http://nas.local/x", false).contains("nas.local"));
    }
}
