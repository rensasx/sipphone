//! The Secret Service of the desktop (GNOME Keyring, KWallet).

use std::sync::Arc;

use keyring_core::{CredentialStore, Result};

pub(super) const MODIFIERS: &[(&str, &str)] = &[];

pub(super) fn open_store() -> Result<Arc<CredentialStore>> {
    Ok(zbus_secret_service_keyring_store::Store::new()?)
}
