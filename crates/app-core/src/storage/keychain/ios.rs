//! The protected data store of iOS.

use std::sync::Arc;

use keyring_core::{CredentialStore, Result};

/// A call can come while the phone is locked; the password stays on this device.
pub(super) const MODIFIERS: &[(&str, &str)] =
    &[("access-policy", "after-first-unlock-this-device-only")];

pub(super) fn open_store() -> Result<Arc<CredentialStore>> {
    Ok(apple_native_keyring_store::protected::Store::new()?)
}
