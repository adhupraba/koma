//! Operating system credential storage with an in-memory session-only fallback (ADR-0029).
//!
//! Secrets are stored under [`SERVICE_ID`] (ADR-0023) and are never written to disk in plain text. Databases store
//! only the opaque key name passed to [`CredentialStore`].

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use keyring_core::api::CredentialStoreApi;
use thiserror::Error;

/// Fixed application identifier used as the service name in OS credential stores (ADR-0023).
///
/// Mirrors `package.metadata.packager.identifier` in `crates/koma-app/Cargo.toml` because
/// `koma-platform` cannot depend on `koma-app`.
pub const SERVICE_ID: &str = "io.github.adhupraba.koma";

/// Whether credentials are persisted by the operating system or kept in memory for the current session only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageMode {
    /// Stored in the operating system's credential store (Secret Service, Credential Manager, or Keychain).
    Persistent,
    /// Kept in memory for this session only because no OS credential store was available (ADR-0029).
    SessionOnly,
}

/// Errors returned by [`CredentialStore`].
///
/// Messages are static and never include keys, secrets, or underlying OS error details (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CredentialError {
    /// The credential key was empty, whitespace-only, or contained a NUL byte.
    #[error("credential key must be non-empty and contain no NUL byte")]
    InvalidKey,
    /// The credential secret was empty.
    #[error("credential secret must not be empty")]
    InvalidSecret,
    /// The operating system store rejected the credential parameters or value.
    #[error("credential rejected by operating system store")]
    Rejected,
    /// The credential exceeded the operating system store's size limit.
    #[error("credential exceeds the operating system store limit")]
    TooLong,
    /// The operating system credential store could not be reached or accessed.
    #[error("operating system credential store is unavailable")]
    Unavailable,
    /// The operating system credential store returned an unexpected error.
    #[error("operating system credential store request failed")]
    Backend,
}

enum Backend {
    Persistent(Arc<keyring_core::CredentialStore>),
    SessionOnly(Mutex<BTreeMap<String, String>>),
}

/// Stores and retrieves passwords, tokens, and user API keys (ADR-0029).
pub struct CredentialStore {
    service: String,
    backend: Backend,
}

impl fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CredentialStore")
            .field("service", &self.service)
            .field("mode", &self.mode())
            .finish_non_exhaustive()
    }
}

impl CredentialStore {
    /// Opens the operating system credential store under [`SERVICE_ID`], falling back to
    /// [`StorageMode::SessionOnly`] if no store is available.
    ///
    /// On Linux this synchronously connects to D-Bus Secret Service, so call it off the UI thread.
    /// On Windows and macOS the native store constructors return `Ok` lazily without probing the
    /// backing store; unavailability surfaces on the first `set`, `get`, or `delete` as
    /// [`CredentialError::Unavailable`]. Callers should check [`CredentialStore::mode`] and inform
    /// the user when running in session-only mode (ADR-0029).
    #[must_use]
    pub fn open() -> Self {
        #[cfg(target_os = "linux")]
        let result = crate::linux::credential_store();
        #[cfg(target_os = "windows")]
        let result = crate::windows::credential_store();
        #[cfg(target_os = "macos")]
        let result = crate::macos::credential_store();
        Self::from_store_result(SERVICE_ID.to_owned(), result)
    }

    /// Creates an in-memory credential store that discards secrets when dropped or when Koma exits.
    #[must_use]
    pub fn session_only() -> Self {
        Self {
            service: SERVICE_ID.to_owned(),
            backend: Backend::SessionOnly(Mutex::new(BTreeMap::new())),
        }
    }

    /// Builds a [`CredentialStore`] from an OS store initialization result, falling back to
    /// [`StorageMode::SessionOnly`] on error.
    pub(crate) fn from_store_result<S>(
        service: String,
        result: keyring_core::Result<Arc<S>>,
    ) -> Self
    where
        S: CredentialStoreApi + Send + Sync + 'static,
    {
        match result {
            Ok(store) => Self {
                service,
                backend: Backend::Persistent(store),
            },
            Err(error) => {
                let kind = map_error(&error);
                tracing::debug!(
                    ?kind,
                    "credential store unavailable; using session-only memory"
                );
                Self {
                    service,
                    backend: Backend::SessionOnly(Mutex::new(BTreeMap::new())),
                }
            }
        }
    }

    /// Reports whether secrets are persisted by the OS or held in memory for this session only.
    #[must_use]
    pub fn mode(&self) -> StorageMode {
        match &self.backend {
            Backend::Persistent(_) => StorageMode::Persistent,
            Backend::SessionOnly(_) => StorageMode::SessionOnly,
        }
    }

    /// Saves `secret` under `key`, replacing any existing value.
    ///
    /// # Errors
    /// Returns [`CredentialError::InvalidKey`] for an empty or whitespace-only key,
    /// [`CredentialError::InvalidSecret`] for an empty secret, or a store error on failure.
    pub fn set(&self, key: &str, secret: &str) -> Result<(), CredentialError> {
        validate_key(key)?;
        if secret.is_empty() {
            return Err(CredentialError::InvalidSecret);
        }
        match &self.backend {
            Backend::Persistent(store) => {
                let entry = store
                    .build(&self.service, key, None)
                    .map_err(|err| map_error(&err))?;
                entry.set_password(secret).map_err(|err| map_error(&err))
            }
            Backend::SessionOnly(map) => {
                lock(map).insert(key.to_owned(), secret.to_owned());
                Ok(())
            }
        }
    }

    /// Reads the secret stored under `key`, returning `Ok(None)` when absent.
    ///
    /// # Errors
    /// Returns [`CredentialError::InvalidKey`] for an empty or whitespace-only key, or a store error on failure.
    pub fn get(&self, key: &str) -> Result<Option<String>, CredentialError> {
        validate_key(key)?;
        match &self.backend {
            Backend::Persistent(store) => {
                let entry = store
                    .build(&self.service, key, None)
                    .map_err(|err| map_error(&err))?;
                match entry.get_password() {
                    Ok(secret) => Ok(Some(secret)),
                    Err(keyring_core::Error::NoEntry) => Ok(None),
                    Err(error) => Err(map_error(&error)),
                }
            }
            Backend::SessionOnly(map) => Ok(lock(map).get(key).cloned()),
        }
    }

    /// Removes the secret stored under `key`, returning `Ok(true)` if an entry existed or `Ok(false)` if absent.
    ///
    /// # Errors
    /// Returns [`CredentialError::InvalidKey`] for an empty or whitespace-only key, or a store error on failure.
    pub fn delete(&self, key: &str) -> Result<bool, CredentialError> {
        validate_key(key)?;
        match &self.backend {
            Backend::Persistent(store) => {
                let entry = store
                    .build(&self.service, key, None)
                    .map_err(|err| map_error(&err))?;
                match entry.delete_credential() {
                    Ok(()) => Ok(true),
                    Err(keyring_core::Error::NoEntry) => Ok(false),
                    Err(error) => Err(map_error(&error)),
                }
            }
            Backend::SessionOnly(map) => Ok(lock(map).remove(key).is_some()),
        }
    }
}

fn validate_key(key: &str) -> Result<(), CredentialError> {
    if key.trim().is_empty() || key.contains('\0') {
        return Err(CredentialError::InvalidKey);
    }
    Ok(())
}

fn map_error(error: &keyring_core::Error) -> CredentialError {
    match error {
        keyring_core::Error::TooLong(_, _) => CredentialError::TooLong,
        keyring_core::Error::NoStorageAccess(_) | keyring_core::Error::NoDefaultStore => {
            CredentialError::Unavailable
        }
        keyring_core::Error::Invalid(_, _) => CredentialError::Rejected,
        _ => CredentialError::Backend,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
