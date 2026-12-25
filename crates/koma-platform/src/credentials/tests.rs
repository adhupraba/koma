use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Mutex};

use keyring_core::Entry;
use keyring_core::api::{CredentialApi, CredentialStoreApi};
use keyring_core::error::Error;

use super::{CredentialError, CredentialStore, SERVICE_ID, StorageMode, lock, map_error};

#[derive(Default)]
struct FakeState {
    entries: BTreeMap<(String, String), String>,
    builds: Vec<(String, String, bool)>,
    fail_build: Option<fn() -> Error>,
    fail_op: Option<fn() -> Error>,
}

struct FakeStore {
    state: Arc<Mutex<FakeState>>,
}

impl FakeStore {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Arc::new(Mutex::new(FakeState::default())),
        })
    }

    fn set_fail_build(&self, fail: Option<fn() -> Error>) {
        lock(&self.state).fail_build = fail;
    }

    fn set_fail_op(&self, fail: Option<fn() -> Error>) {
        lock(&self.state).fail_op = fail;
    }
}

struct FakeCredential {
    service: String,
    key: String,
    state: Arc<Mutex<FakeState>>,
}

impl CredentialApi for FakeCredential {
    fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
        let mut state = lock(&self.state);
        if let Some(fail) = state.fail_op {
            return Err(fail());
        }
        let value = String::from_utf8(secret.to_vec())
            .map_err(|err| Error::BadEncoding(err.into_bytes()))?;
        state
            .entries
            .insert((self.service.clone(), self.key.clone()), value);
        Ok(())
    }

    fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
        let state = lock(&self.state);
        if let Some(fail) = state.fail_op {
            return Err(fail());
        }
        state
            .entries
            .get(&(self.service.clone(), self.key.clone()))
            .map(|value| value.as_bytes().to_vec())
            .ok_or(Error::NoEntry)
    }

    fn delete_credential(&self) -> keyring_core::Result<()> {
        let mut state = lock(&self.state);
        if let Some(fail) = state.fail_op {
            return Err(fail());
        }
        state
            .entries
            .remove(&(self.service.clone(), self.key.clone()))
            .map(drop)
            .ok_or(Error::NoEntry)
    }

    fn get_credential(&self) -> keyring_core::Result<Option<Arc<keyring_core::Credential>>> {
        Ok(None)
    }

    fn get_specifiers(&self) -> Option<(String, String)> {
        Some((self.service.clone(), self.key.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CredentialStoreApi for FakeStore {
    fn vendor(&self) -> String {
        "koma-fake".to_owned()
    }

    fn id(&self) -> String {
        "fake-1".to_owned()
    }

    fn build(
        &self,
        service: &str,
        user: &str,
        modifiers: Option<&HashMap<&str, &str>>,
    ) -> keyring_core::Result<Entry> {
        let mut state = lock(&self.state);
        state
            .builds
            .push((service.to_owned(), user.to_owned(), modifiers.is_none()));
        if let Some(fail) = state.fail_build {
            return Err(fail());
        }
        Ok(Entry::new_with_credential(Arc::new(FakeCredential {
            service: service.to_owned(),
            key: user.to_owned(),
            state: Arc::clone(&self.state),
        })))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

fn no_access() -> Error {
    Error::NoStorageAccess(Box::new(io::Error::other("locked")))
}

fn too_long() -> Error {
    Error::TooLong("secret".to_owned(), 64)
}

fn invalid() -> Error {
    Error::Invalid("key".to_owned(), "bad".to_owned())
}

fn platform_failure() -> Error {
    Error::PlatformFailure(Box::new(io::Error::other("boom")))
}

fn bad_encoding() -> Error {
    Error::BadEncoding(vec![0xff])
}

#[test]
fn session_only_round_trips_validates_and_redacts() {
    let store = CredentialStore::session_only();
    assert_eq!(store.mode(), StorageMode::SessionOnly);
    assert_eq!(store.get("smb-nas-1"), Ok(None));
    assert_eq!(store.delete("smb-nas-1"), Ok(false));

    assert_eq!(store.set("smb-nas-1", "super-secret-value"), Ok(()));
    assert_eq!(
        store.get("smb-nas-1"),
        Ok(Some("super-secret-value".to_owned()))
    );
    assert_eq!(store.set("smb-nas-1", "rotated-secret"), Ok(()));
    assert_eq!(
        store.get("smb-nas-1"),
        Ok(Some("rotated-secret".to_owned()))
    );

    let dbg = format!("{store:?}");
    assert!(dbg.contains(SERVICE_ID));
    assert!(dbg.contains("SessionOnly"));
    assert!(!dbg.contains("rotated-secret"));
    assert!(!dbg.contains("smb-nas-1"));

    for bad_key in ["", "   \t\n", "a\0b"] {
        assert_eq!(
            store.set(bad_key, "secret"),
            Err(CredentialError::InvalidKey)
        );
        assert_eq!(store.get(bad_key), Err(CredentialError::InvalidKey));
        assert_eq!(store.delete(bad_key), Err(CredentialError::InvalidKey));
    }
    assert_eq!(
        store.set("smb-nas-1", ""),
        Err(CredentialError::InvalidSecret)
    );

    assert_eq!(store.delete("smb-nas-1"), Ok(true));
    assert_eq!(store.delete("smb-nas-1"), Ok(false));
    assert_eq!(store.get("smb-nas-1"), Ok(None));
}

#[test]
fn persistent_store_round_trips_and_maps_errors() {
    let fake = FakeStore::new();
    let store = CredentialStore::from_store_result(SERVICE_ID.to_owned(), Ok(Arc::clone(&fake)));
    assert_eq!(store.mode(), StorageMode::Persistent);

    assert_eq!(store.get("tmdb-key"), Ok(None));
    assert_eq!(store.delete("tmdb-key"), Ok(false));
    assert_eq!(store.set("tmdb-key", "secret-token"), Ok(()));
    assert_eq!(store.get("tmdb-key"), Ok(Some("secret-token".to_owned())));
    assert_eq!(SERVICE_ID, "io.github.adhupraba.koma");
    let dbg = format!("{store:?}");
    assert!(dbg.contains("Persistent"));
    assert!(!dbg.contains("tmdb-key"));
    assert!(!dbg.contains("secret-token"));
    let builds = lock(&fake.state).builds.clone();
    assert!(!builds.is_empty());
    assert!(
        builds
            .iter()
            .all(|(service, user, no_mods)| service == SERVICE_ID
                && user == "tmdb-key"
                && *no_mods)
    );

    fake.set_fail_op(Some(no_access));
    assert_eq!(
        store.set("tmdb-key", "x"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(store.get("tmdb-key"), Err(CredentialError::Unavailable));
    assert_eq!(store.delete("tmdb-key"), Err(CredentialError::Unavailable));

    fake.set_fail_op(Some(too_long));
    assert_eq!(store.set("tmdb-key", "x"), Err(CredentialError::TooLong));

    fake.set_fail_op(Some(invalid));
    assert_eq!(store.set("tmdb-key", "x"), Err(CredentialError::Rejected));

    fake.set_fail_op(Some(bad_encoding));
    assert_eq!(store.get("tmdb-key"), Err(CredentialError::Backend));

    fake.set_fail_op(Some(platform_failure));
    assert_eq!(store.delete("tmdb-key"), Err(CredentialError::Backend));

    fake.set_fail_op(None);
    fake.set_fail_build(Some(no_access));
    assert_eq!(
        store.set("tmdb-key", "x"),
        Err(CredentialError::Unavailable)
    );
    assert_eq!(store.get("tmdb-key"), Err(CredentialError::Unavailable));
    assert_eq!(store.delete("tmdb-key"), Err(CredentialError::Unavailable));

    fake.set_fail_build(None);
    assert_eq!(store.delete("tmdb-key"), Ok(true));
    assert_eq!(store.get("tmdb-key"), Ok(None));
}

#[test]
fn init_error_falls_back_to_session_only_and_maps_variants() {
    let store = CredentialStore::from_store_result::<FakeStore>(
        SERVICE_ID.to_owned(),
        Err(Error::NoDefaultStore),
    );
    assert_eq!(store.mode(), StorageMode::SessionOnly);
    assert_eq!(store.set("k", "v"), Ok(()));
    assert_eq!(store.get("k"), Ok(Some("v".to_owned())));

    assert_eq!(
        map_error(&Error::NoDefaultStore),
        CredentialError::Unavailable
    );
    assert_eq!(map_error(&no_access()), CredentialError::Unavailable);
    assert_eq!(map_error(&too_long()), CredentialError::TooLong);
    assert_eq!(map_error(&invalid()), CredentialError::Rejected);
    assert_eq!(map_error(&platform_failure()), CredentialError::Backend);
    assert_eq!(map_error(&bad_encoding()), CredentialError::Backend);
    assert_eq!(
        map_error(&Error::NotSupportedByStore("nope".to_owned())),
        CredentialError::Backend
    );
    for (err, expected) in [
        (
            CredentialError::InvalidKey,
            "credential key must be non-empty and contain no NUL byte",
        ),
        (
            CredentialError::InvalidSecret,
            "credential secret must not be empty",
        ),
        (
            CredentialError::Rejected,
            "credential rejected by operating system store",
        ),
        (
            CredentialError::TooLong,
            "credential exceeds the operating system store limit",
        ),
        (
            CredentialError::Unavailable,
            "operating system credential store is unavailable",
        ),
        (
            CredentialError::Backend,
            "operating system credential store request failed",
        ),
    ] {
        assert_eq!(err.to_string(), expected);
    }
}

#[test]
fn open_returns_persistent_or_session_only_without_mutating_host_store() {
    let store = CredentialStore::open();
    assert!(matches!(
        store.mode(),
        StorageMode::Persistent | StorageMode::SessionOnly
    ));
}
