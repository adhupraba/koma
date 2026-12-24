//! Per-provider pacing so bulk metadata and artwork jobs respect remote rate limits.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::policy::ProviderId;

/// Tracks the earliest next request time per [`ProviderId`].
#[derive(Debug, Default)]
pub struct RateLimiter {
    next_allowed: Mutex<HashMap<ProviderId, Instant>>,
}

impl RateLimiter {
    /// Creates an empty rate limiter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserves the next slot for `provider` at `now` and returns how long the caller must wait before sending.
    pub fn reserve_delay(
        &self,
        provider: ProviderId,
        now: Instant,
        min_interval: Duration,
    ) -> Duration {
        if min_interval.is_zero() {
            return Duration::ZERO;
        }
        let mut map = self
            .next_allowed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let start = map
            .get(&provider)
            .copied()
            .map_or(now, |next| next.max(now));
        let delay = start.saturating_duration_since(now);
        if let Some(after) = start.checked_add(min_interval) {
            map.insert(provider, after);
        }
        delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limiter_spaces_requests_per_provider_independently() {
        let limiter = RateLimiter::new();
        let t0 = Instant::now();
        let interval = Duration::from_millis(100);

        assert_eq!(
            limiter.reserve_delay(ProviderId::Tmdb, t0, interval),
            Duration::ZERO
        );
        assert_eq!(
            limiter.reserve_delay(ProviderId::Tmdb, t0, interval),
            Duration::from_millis(100)
        );
        assert_eq!(
            limiter.reserve_delay(ProviderId::Tmdb, t0 + Duration::from_millis(40), interval),
            Duration::from_millis(160)
        );
        assert_eq!(
            limiter.reserve_delay(ProviderId::Fanart, t0, interval),
            Duration::ZERO
        );
        assert_eq!(
            limiter.reserve_delay(ProviderId::Custom, t0, Duration::ZERO),
            Duration::ZERO
        );
        // Once the reserved window has passed, the next request proceeds immediately.
        assert_eq!(
            limiter.reserve_delay(ProviderId::Tmdb, t0 + Duration::from_secs(1), interval),
            Duration::ZERO
        );
        // Huge intervals do not panic on Instant overflow.
        assert_eq!(
            limiter.reserve_delay(ProviderId::Custom, t0, Duration::MAX),
            Duration::ZERO
        );
    }
}
