//! The password store of the OS, one and the same interface on all of them.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use keyring_core::{Entry, Error, Result};

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "android")]
use android as os;
#[cfg(target_os = "ios")]
use ios as os;
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;
#[cfg(windows)]
use windows as os;

/// The way of one `Storage` to the password store of the OS.
#[derive(Default)]
pub(super) struct Keychain {
    /// Whether the store could be opened; `None` until the first use.
    opened: Mutex<Option<bool>>,
}

impl Keychain {
    /// The entry of `service` for `user`.
    pub(super) fn entry(&self, service: &str, user: &str) -> Result<Entry> {
        self.open(|| {
            if keyring_core::get_default_store().is_none() {
                keyring_core::set_default_store(os::open_store()?);
            }
            Ok(())
        })?;
        let modifiers: HashMap<&str, &str> = os::MODIFIERS.iter().copied().collect();
        Entry::new_with_modifiers(service, user, &modifiers)
    }

    /// Opens the store at the first use only. An OS without one is not asked again for every
    /// password, and two jobs never open it side by side.
    fn open(&self, store: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut opened = self.opened.lock().unwrap_or_else(PoisonError::into_inner);
        let is_open = *opened.get_or_insert_with(|| {
            store()
                .inspect_err(|err| tracing::warn!(%err, "the OS has no password store for us"))
                .is_ok()
        });
        if is_open {
            Ok(())
        } else {
            Err(Error::NoDefaultStore)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_store_that_could_not_be_opened_is_not_asked_again() {
        let keychain = Keychain::default();
        let mut asked = 0;
        for _ in 0..3 {
            let opened = keychain.open(|| {
                asked += 1;
                Err(Error::NoDefaultStore)
            });
            assert!(opened.is_err());
        }
        assert_eq!(asked, 1);
    }
}
