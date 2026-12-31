//! macOS appearance from the user defaults, and the notification that it has changed.

use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{ClassType, define_class, msg_send, sel};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotificationSuspensionBehavior, NSUserDefaults, ns_string,
};

/// Whether the app asks the OS for its appearance by itself.
///
/// WORKAROUND(iced 0.14.0): it fixes the appearance of its windows, so `winit` does not report that the
/// OS has changed its own. Delete when `iced` reports it all the same; then this OS uses `fallback.rs`.
pub const ASKS_OS_THEME: bool = true;

/// The OS tells when it changes; see [`watch_os_theme`].
pub const THEME_CHECK_INTERVAL: Option<Duration> = None;

static CHANGED: AtomicBool = AtomicBool::new(false);

define_class!(
    // SAFETY: `NSObject` asks nothing of its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    struct ThemeWatcher;

    impl ThemeWatcher {
        #[unsafe(method(themeChanged:))]
        fn theme_changed(&self, _notification: &AnyObject) {
            CHANGED.store(true, Ordering::Release);
            crate::backend::wake::wake();
        }
    }
);

/// From now on [`take_theme_changed`] knows of every change.
pub fn watch_os_theme() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: `new` of a subclass of `NSObject` without instance variables.
        let watcher: Retained<ThemeWatcher> = unsafe { msg_send![ThemeWatcher::class(), new] };
        // SAFETY: the watcher has the method, with the one argument a notification brings, and it
        // is never released (see below).
        unsafe {
            NSDistributedNotificationCenter::defaultCenter()
                .addObserver_selector_name_object_suspensionBehavior(
                    &watcher,
                    sel!(themeChanged:),
                    Some(ns_string!("AppleInterfaceThemeChangedNotification")),
                    None,
                    // Also while another app is in front.
                    NSNotificationSuspensionBehavior::DeliverImmediately,
                );
        }
        // The center does not retain it, and it watches as long as the app runs.
        std::mem::forget(watcher);
    });
}

pub fn take_theme_changed() -> bool {
    CHANGED.swap(false, Ordering::AcqRel)
}

pub fn query_os_dark_mode() -> Option<bool> {
    let style = NSUserDefaults::standardUserDefaults()
        .stringForKey(ns_string!("AppleInterfaceStyle"))
        .map(|style| style.to_string());
    Some(style.is_some_and(|style| style.eq_ignore_ascii_case("Dark")))
}
