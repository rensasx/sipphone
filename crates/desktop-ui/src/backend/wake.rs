//! Wakes the app when the OS has something for it (a tray menu, the Dock, a headset, a second start, a quit request, another
//! appearance), so that an idle app sleeps instead of looking several times a second.

use tokio::sync::Notify;

static WAKE: Notify = Notify::const_new();

/// The OS has left something to be taken. Safe to call from any thread.
#[allow(dead_code, reason = "mobile has nothing that calls it")]
pub fn wake() {
    WAKE.notify_one();
}

/// Completes after a [`wake`], also one that came before.
pub async fn woken() {
    WAKE.notified().await;
}
