//! Third-party API key resolution (ADR-0009, ADR-0028).

use std::fmt;

/// Required TMDB API attribution text displayed in Settings -> About (third-party services doc).
pub const TMDB_ATTRIBUTION: &str =
    "This product uses the TMDB API but is not endorsed or certified by TMDB.";

/// Where an active API key came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeySource {
    /// Embedded at compile time in an official release build via `option_env!`.
    BuiltIn,
    /// Supplied by the user at runtime (Settings override or personal key).
    User,
    /// No key is configured; only the affected feature is disabled.
    Missing,
}

/// A resolved API key paired with its [`KeySource`]. Its `Debug` never prints the key value (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedKey {
    value: Option<String>,
    source: KeySource,
}

impl ResolvedKey {
    /// Returns the key string when configured.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// Returns where this key originated.
    #[must_use]
    pub const fn source(&self) -> KeySource {
        self.source
    }
}

impl fmt::Debug for ResolvedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedKey")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Build-time project TMDB key injected in tagged release builds (ADR-0009).
pub const BUILT_IN_TMDB_KEY: Option<&str> = option_env!("KOMA_TMDB_API_KEY");

/// Build-time project Fanart.tv project key injected in tagged release builds (ADR-0009).
pub const BUILT_IN_FANART_PROJECT_KEY: Option<&str> = option_env!("KOMA_FANART_PROJECT_KEY");

/// Holds build-time project keys and optional user overrides (ADR-0009).
///
/// No keys are stored in the repository. Missing keys disable only the affected provider while local playback and
/// NFO parsing keep working.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ApiKeys {
    built_in_tmdb: Option<String>,
    built_in_fanart_project: Option<String>,
    user_tmdb: Option<String>,
    user_fanart_project: Option<String>,
    user_fanart_personal: Option<String>,
}

impl ApiKeys {
    /// Constructs keys with explicit built-in project values (pass [`BUILT_IN_TMDB_KEY`] and
    /// [`BUILT_IN_FANART_PROJECT_KEY`] in production builds).
    #[must_use]
    pub fn with_built_in(tmdb: Option<&str>, fanart_project: Option<&str>) -> Self {
        Self {
            built_in_tmdb: non_empty_opt(tmdb),
            built_in_fanart_project: non_empty_opt(fanart_project),
            user_tmdb: None,
            user_fanart_project: None,
            user_fanart_personal: None,
        }
    }

    /// Overrides the TMDB key with a user-supplied value.
    #[must_use]
    pub fn with_user_tmdb(mut self, key: Option<&str>) -> Self {
        self.user_tmdb = non_empty_opt(key);
        self
    }

    /// Overrides the Fanart.tv project key with a user-supplied value.
    #[must_use]
    pub fn with_user_fanart_project(mut self, key: Option<&str>) -> Self {
        self.user_fanart_project = non_empty_opt(key);
        self
    }

    /// Sets the optional Fanart.tv personal (`client_key`) value.
    #[must_use]
    pub fn with_user_fanart_personal(mut self, key: Option<&str>) -> Self {
        self.user_fanart_personal = non_empty_opt(key);
        self
    }

    /// Resolves the active TMDB key (user override wins over built-in).
    #[must_use]
    pub fn tmdb(&self) -> ResolvedKey {
        resolve(self.user_tmdb.as_deref(), self.built_in_tmdb.as_deref())
    }

    /// Resolves the active Fanart.tv project key (user override wins over built-in).
    #[must_use]
    pub fn fanart_project(&self) -> ResolvedKey {
        resolve(
            self.user_fanart_project.as_deref(),
            self.built_in_fanart_project.as_deref(),
        )
    }

    /// Resolves the optional Fanart.tv personal key (user-only).
    #[must_use]
    pub fn fanart_personal(&self) -> ResolvedKey {
        resolve(self.user_fanart_personal.as_deref(), None)
    }
}

impl fmt::Debug for ApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiKeys")
            .field("tmdb", &self.tmdb().source())
            .field("fanart_project", &self.fanart_project().source())
            .field("fanart_personal", &self.fanart_personal().source())
            .finish()
    }
}

fn non_empty_opt(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn resolve(user: Option<&str>, built_in: Option<&str>) -> ResolvedKey {
    if let Some(val) = user {
        return ResolvedKey {
            value: Some(val.to_owned()),
            source: KeySource::User,
        };
    }
    if let Some(val) = built_in {
        return ResolvedKey {
            value: Some(val.to_owned()),
            source: KeySource::BuiltIn,
        };
    }
    ResolvedKey {
        value: None,
        source: KeySource::Missing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_prefer_user_override_and_ignore_blank_values() {
        let missing = ApiKeys::with_built_in(Some("   "), None);
        assert_eq!(missing.tmdb().source(), KeySource::Missing);
        assert_eq!(missing.tmdb().as_str(), None);
        assert_eq!(missing.fanart_project().source(), KeySource::Missing);
        assert_eq!(missing.fanart_personal().source(), KeySource::Missing);

        let built_in = ApiKeys::with_built_in(Some(" BUILTIN_TMDB "), Some("BUILTIN_FANART"));
        assert_eq!(built_in.tmdb().source(), KeySource::BuiltIn);
        assert_eq!(built_in.tmdb().as_str(), Some("BUILTIN_TMDB"));
        assert_eq!(built_in.fanart_project().source(), KeySource::BuiltIn);
        let blank_override = built_in.clone().with_user_tmdb(Some("   "));
        assert_eq!(blank_override.tmdb().source(), KeySource::BuiltIn);
        assert_eq!(blank_override.tmdb().as_str(), Some("BUILTIN_TMDB"));

        let overridden = built_in
            .with_user_tmdb(Some("USER_TMDB"))
            .with_user_fanart_project(Some("USER_FANART"))
            .with_user_fanart_personal(Some("USER_CLIENT"));
        assert_eq!(overridden.tmdb().source(), KeySource::User);
        assert_eq!(overridden.tmdb().as_str(), Some("USER_TMDB"));
        assert_eq!(overridden.fanart_project().source(), KeySource::User);
        assert_eq!(overridden.fanart_personal().source(), KeySource::User);
        assert_eq!(overridden.fanart_personal().as_str(), Some("USER_CLIENT"));

        let dbg = format!("{overridden:?}");
        let key_dbg = format!("{:?}", overridden.tmdb());
        for secret in ["USER_TMDB", "USER_FANART", "USER_CLIENT", "BUILTIN_TMDB"] {
            assert!(!dbg.contains(secret), "{dbg}");
            assert!(!key_dbg.contains(secret), "{key_dbg}");
        }
        assert!(dbg.contains("User"));
        assert!(key_dbg.contains("User"));
    }

    #[test]
    fn from_env_constants_and_attribution_are_valid() {
        let env_keys = ApiKeys::with_built_in(BUILT_IN_TMDB_KEY, BUILT_IN_FANART_PROJECT_KEY);
        let _ = env_keys.tmdb().source();
        assert_eq!(
            TMDB_ATTRIBUTION,
            "This product uses the TMDB API but is not endorsed or certified by TMDB."
        );
    }
}
