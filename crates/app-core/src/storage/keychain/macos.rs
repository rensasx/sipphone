//! The login Keychain.

use std::sync::Arc;

use keyring_core::{CredentialStore, Result};

pub(super) const MODIFIERS: &[(&str, &str)] = &[];

pub(super) fn open_store() -> Result<Arc<CredentialStore>> {
    Ok(apple_native_keyring_store::keychain::Store::new()?)
}
