//! Linux desktops may have no tray at all (plain GNOME): the session bus knows whether one is shown.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

/// A tray can appear or go away while the app runs (GNOME extension toggled, shell restarted).
pub const WATCHES_TRAY: bool = true;

const BUS_TIMEOUT: Duration = Duration::from_secs(2);
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

static BUS: Mutex<Option<Connection>> = Mutex::new(None);

/// Whether something on this desktop shows tray icons; `None` when the bus did not answer.
/// Blocking: call it from `spawn_blocking`.
pub fn query_tray_visible() -> Option<bool> {
    let mut bus = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    let result = match bus.take() {
        Some(connection) => Ok(connection),
        None => Builder::session().and_then(|b| b.method_timeout(BUS_TIMEOUT).build()),
    }
    .and_then(|connection| Ok((ask(&connection)?, connection)));
    match result {
        Ok((visible, connection)) => {
            *bus = Some(connection);
            Some(visible)
        }
        Err(err) => {
            tracing::debug!(%err, "could not ask the session bus about the tray");
            None
        }
    }
}

fn ask(bus: &Connection) -> zbus::Result<bool> {
    let running: bool = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &WATCHER,
        )?
        .body()
        .deserialize()?;
    if !running {
        return Ok(false);
    }
    let reply = bus.call_method(
        Some(WATCHER),
        WATCHER_PATH,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(WATCHER, "IsStatusNotifierHostRegistered"),
    )?;
    let body = reply.body();
    let shown: Value<'_> = body.deserialize()?;
    Ok(bool::try_from(shown)?)
}
