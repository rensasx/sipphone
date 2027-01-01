//! The password store of the OS, one and the same interface on all of them.

use std::collections::HashMap;

use keyring_core::{Entry, Result};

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

/// The entry of `service` for `user`. The store is opened at the first use; when the OS refuses,
/// the next call tries again.
pub(super) fn entry(service: &str, user: &str) -> Result<Entry> {
    if keyring_core::get_default_store().is_none() {
        keyring_core::set_default_store(os::open_store()?);
    }
    let modifiers: HashMap<&str, &str> = os::MODIFIERS.iter().copied().collect();
    Entry::new_with_modifiers(service, user, &modifiers)
}
