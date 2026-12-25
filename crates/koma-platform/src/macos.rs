//! macOS operating system adapters (ADR-0019, ADR-0061).

use std::sync::Arc;

/// Opens macOS Keychain Services (ADR-0029).
pub(crate) fn credential_store()
-> keyring_core::Result<Arc<apple_native_keyring_store::keychain::Store>> {
    apple_native_keyring_store::keychain::Store::new()
}
