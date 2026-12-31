//! Timers that run while a call rings or runs, or while what they keep true is on screen.

use std::time::Duration;

use app_core::AppAction;
use iced::{Subscription, time};

use super::ShellMessage;
use super::hiding::AppWindows;
use crate::screen::{ConsoleTab, NavTab, SettingsTab};

/// While the sound devices are on screen, they are listed again at this interval.
const DEVICE_WATCH_INTERVAL: Duration = Duration::from_secs(3);

/// The clocks on screen show whole seconds.
const CLOCK_INTERVAL: Duration = Duration::from_secs(1);

/// The ringtone repeats at this interval while a call rings (one preview is under a second).
const RING_INTERVAL: Duration = Duration::from_secs(3);

impl super::Shell {
    /// Repeats the ringtone while an incoming call rings and neither DND nor Silence is on.
    pub(super) fn ring_subscription(&self) -> Subscription<ShellMessage> {
        if !self.core.state().rings_aloud() {
            return Subscription::none();
        }
        time::every(RING_INTERVAL).map(|_| ShellMessage::Action(AppAction::Ring))
    }

    /// Moves the clocks on. The one of a call counts these ticks, so it needs them hidden or not; the
    /// others know since when they run, and only have to be drawn again.
    pub(super) fn clock_subscription(&self) -> Subscription<ShellMessage> {
        if !self.clock_runs() {
            return Subscription::none();
        }
        time::every(CLOCK_INTERVAL).map(|_| ShellMessage::Action(AppAction::TickCall))
    }

    fn clock_runs(&self) -> bool {
        self.core.state().has_running_call() || self.shows_clock_without_call()
    }

    /// Whether a lamp or a parked call with a clock is on screen, in the main window or the console.
    fn shows_clock_without_call(&self) -> bool {
        if self.windows != AppWindows::Shown {
            return false;
        }
        let app = self.core.state();
        let nav = self.screen.nav;
        let console = self.blf_id.map(|_| self.screen.console_tab);
        let contacts = nav == NavTab::Contacts || console == Some(ConsoleTab::Contacts);
        let parking = nav == NavTab::Parking || console == Some(ConsoleTab::Parking);
        (contacts && app.has_active_blf_timers())
            || (parking && app.parked_calls().next().is_some())
    }

    /// Keeps the lists of sound devices true while they are on screen. Running calls follow the
    /// devices without it: the engine does that.
    pub(super) fn device_watch_subscription(&self) -> Subscription<ShellMessage> {
        let shown = self.windows == AppWindows::Shown
            && self.screen.settings_open
            && self.screen.settings_tab == SettingsTab::Audio;
        if !shown {
            return Subscription::none();
        }
        time::every(DEVICE_WATCH_INTERVAL)
            .map(|_| ShellMessage::Action(AppAction::RefreshAudioDevices))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use app_core::{LineId, Presence, SipLine};
    use iced::window;

    use super::super::Shell;
    use super::super::tests::{put_active, test_shell};
    use super::*;

    /// A shell with a busy lamp and a parked call; each of them has a clock.
    fn shell_with_clocks() -> Shell {
        let mut shell = test_shell();
        let app = shell.core.state_mut();
        let mut line = SipLine::new_template(LineId::from_u128(1), 1);
        line.domain = String::from("pbx.example");
        app.lines = vec![line];
        app.show_blf = true;
        app.apply(AppAction::AddContact {
            name: String::from("Ona"),
            number: String::from("1001"),
        });
        let contact = &mut app.contacts[0];
        contact.blf_subscribe = true;
        contact.presence = Presence::Busy;
        contact.presence_since = Some(Instant::now());
        app.show_parking_for_test(LineId::from_u128(1), &["701"], &["701"]);
        shell
    }

    #[test]
    fn lamps_and_parked_calls_tick_only_where_they_are_seen() {
        let mut shell = shell_with_clocks();
        for (nav, seen) in [
            (NavTab::Phone, false),
            (NavTab::Contacts, true),
            (NavTab::History, false),
            (NavTab::Parking, true),
        ] {
            shell.screen.nav = nav;
            assert_eq!(shell.shows_clock_without_call(), seen, "{nav:?}");
        }

        shell.screen.nav = NavTab::Phone;
        shell.blf_id = Some(window::Id::unique());
        for (tab, seen) in [
            (ConsoleTab::Contacts, true),
            (ConsoleTab::History, false),
            (ConsoleTab::Parking, true),
        ] {
            shell.screen.console_tab = tab;
            assert_eq!(shell.shows_clock_without_call(), seen, "{tab:?}");
        }
    }

    #[test]
    fn hidden_windows_have_no_clock_but_a_call_goes_on_counting() {
        let mut shell = shell_with_clocks();
        shell.screen.nav = NavTab::Contacts;
        for windows in [AppWindows::Minimized, AppWindows::Hidden] {
            shell.windows = windows;
            assert!(!shell.clock_runs(), "{windows:?}");
        }
        put_active(&mut shell, 7);
        assert!(shell.clock_runs(), "a call counts its seconds by the ticks");
    }

    #[test]
    fn a_list_without_a_clock_does_not_tick() {
        let mut shell = test_shell();
        for nav in [NavTab::Contacts, NavTab::Parking] {
            shell.screen.nav = nav;
            assert!(!shell.clock_runs(), "{nav:?}");
        }
    }
}
