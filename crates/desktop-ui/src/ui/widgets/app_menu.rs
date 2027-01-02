//! In-app application menu for platforms without a global menu bar (Windows, Linux, mobile).
//!
//! macOS uses the native menu bar instead (`backend/app_menu/`).

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length};

use crate::screen::{ConsoleTab, ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::theme::{self, Palette};

/// Whether the in-app menu button should be shown on this platform.
pub const fn is_enabled() -> bool {
    !cfg!(target_os = "macos")
}

/// Top-bar button that toggles the application menu.
pub fn menu_button<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    theme::with_tooltip(
        p,
        button(
            container(text("☰").size(15).color(if state.screen.app_menu_open {
                p.accent_text
            } else {
                p.text_secondary
            }))
            .width(18)
            .height(18)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .padding([5, 6])
        .on_press(ScreenAction::ToggleAppMenu)
        .style(theme::action_tile_style(p, state.screen.app_menu_open)),
        s.tip_app_menu,
    )
}

fn item<'a>(p: Palette, label: &'a str, action: ScreenAction) -> Element<'a, ScreenAction> {
    button(text(label).size(12).color(p.text_primary))
        .width(Length::Fill)
        .padding([7, 10])
        .on_press(action)
        .style(theme::nav_button_style(p, false))
        .into()
}

fn separator<'a>(p: Palette) -> Element<'a, ScreenAction> {
    container(Space::new().width(Length::Fill).height(1))
        .style(move |_| container::Style {
            background: Some(p.border_subtle.into()),
            ..Default::default()
        })
        .into()
}

fn header<'a>(p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    row![
        text(i18n::APP_NAME).size(13).color(p.text_primary),
        Space::new().width(Length::Fill),
        text(format!("{} {}", s.menu_version, env!("CARGO_PKG_VERSION")))
            .size(10)
            .color(p.text_muted),
    ]
    .align_y(Alignment::Center)
    .padding([4, 10])
    .into()
}

/// Dropdown popover anchored under the top-bar menu button.
pub fn popover<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let menu = column![
        header(p, s),
        separator(p),
        item(p, s.menu_paste, ScreenAction::PasteToDialer),
        item(p, s.menu_copy, ScreenAction::CopyDialInput),
        item(p, s.menu_clear, ScreenAction::ClearDial),
        separator(p),
        item(
            p,
            s.nav_contacts,
            ScreenAction::ToggleConsoleTab(ConsoleTab::Contacts)
        ),
        item(
            p,
            s.nav_history,
            ScreenAction::ToggleConsoleTab(ConsoleTab::History)
        ),
        item(
            p,
            s.nav_parking,
            ScreenAction::ToggleConsoleTab(ConsoleTab::Parking)
        ),
        item(p, s.nav_settings, ScreenAction::OpenSettings),
        separator(p),
        item(p, s.menu_quit, ScreenAction::AskQuit),
    ]
    .spacing(3);

    let popover = container(menu)
        .width(232)
        .padding(8)
        .style(move |_| theme::popover_style(p, 14.0));

    container(column![Space::new().height(48), popover])
        .width(Length::Fill)
        .height(Length::Fill)
        .padding([0, 16])
        .align_x(Alignment::Start)
        .align_y(Alignment::Start)
        .into()
}
