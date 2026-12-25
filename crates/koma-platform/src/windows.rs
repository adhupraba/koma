//! Windows operating system adapters (ADR-0019, ADR-0061).

use std::sync::Arc;

/// Opens Windows Credential Manager (ADR-0029).
pub(crate) fn credential_store() -> keyring_core::Result<Arc<windows_native_keyring_store::Store>> {
    windows_native_keyring_store::Store::new()
}
