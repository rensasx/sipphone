//! Settings → Display: the keypad, the busy lamps and the windows.

use iced::Element;

use super::DESKTOP;
use super::rows::{self, Label};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::theme::Palette;
use app_core::{AppAction, Presence};

pub(super) fn display_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let app = state.app;
    // Without an action the switch is disabled.
    let switch = |name, on, usable: bool, action| {
        let action = usable.then_some(ScreenAction::App(action));
        rows::switch(p, Label::new(p, name), on, action)
    };
    let timer =
        |name, on, presence| switch(name, on, app.show_blf, AppAction::ToggleBlfTimer(presence));
    let separate = DESKTOP && app.separate_console_window;
    vec![
        rows::group(
            p,
            s.appearance_layout,
            vec![
                switch(
                    s.toggle_compact_keypad,
                    app.compact_keypad,
                    true,
                    AppAction::ToggleCompactKeypad,
                ),
                switch(
                    s.toggle_keypad_letters,
                    app.show_keypad_letters,
                    true,
                    AppAction::ToggleKeypadLetters,
                ),
                switch(
                    s.toggle_show_domain,
                    app.show_domain_on_display,
                    true,
                    AppAction::ToggleShowDomain,
                ),
            ],
        ),
        rows::group(
            p,
            s.blf_timers_label,
            vec![
                switch(
                    s.toggle_show_blf,
                    app.show_blf,
                    true,
                    AppAction::ToggleShowBlf,
                ),
                timer(
                    s.blf_timer_ringing,
                    app.blf_timers.ringing,
                    Presence::Ringing,
                ),
                timer(s.blf_timer_busy, app.blf_timers.busy, Presence::Busy),
                timer(
                    s.blf_timer_available,
                    app.blf_timers.available,
                    Presence::Available,
                ),
            ],
        ),
        rows::group(
            p,
            s.appearance_window,
            vec![
                switch(
                    s.toggle_always_on_top,
                    app.always_on_top,
                    DESKTOP,
                    AppAction::ToggleAlwaysOnTop,
                ),
                switch(
                    s.toggle_separate_console_window,
                    separate,
                    DESKTOP,
                    AppAction::ToggleSeparateConsoleWindow,
                ),
                switch(
                    s.toggle_dock_console,
                    app.dock_console,
                    separate,
                    AppAction::ToggleDockConsole,
                ),
            ],
        ),
    ]
}
