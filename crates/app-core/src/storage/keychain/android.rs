//! The Android Keystore. The shell must have set `ndk_context` before the first `AppCore`.

use std::sync::Arc;

use keyring_core::{CredentialStore, Result};

pub(super) const MODIFIERS: &[(&str, &str)] = &[];

pub(super) fn open_store() -> Result<Arc<CredentialStore>> {
    Ok(android_native_keyring_store::Store::new()?)
}
