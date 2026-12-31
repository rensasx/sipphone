//! Floating glass bottom navigation dock with centered vector SVG icons.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Border, Color, Element, Length};

use crate::screen::{ConsoleTab, NavTab, ScreenAction, ViewState};
use crate::ui::i18n;
use crate::ui::icons::{self, IconKind};
use crate::ui::keys;
use crate::ui::theme::{self, Palette};

pub fn view<'a>(state: ViewState<'a>, p: Palette, console_open: bool) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let use_separate =
        !cfg!(any(target_os = "ios", target_os = "android")) && state.app.separate_console_window;
    // Whether the tab is shown, and what a click on it does.
    let side = |tab: ConsoleTab, nav: NavTab| {
        if use_separate {
            let shown = console_open && state.screen.console_tab == tab;
            (shown, ScreenAction::ToggleConsoleTab(tab))
        } else {
            (state.screen.nav == nav, ScreenAction::SelectNav(nav))
        }
    };
    let (contacts_active, contacts_action) = side(ConsoleTab::Contacts, NavTab::Contacts);
    let (history_active, history_action) = side(ConsoleTab::History, NavTab::History);
    let (parking_active, parking_action) = side(ConsoleTab::Parking, NavTab::Parking);

    container(
        container(
            row![
                tab_item(
                    p,
                    IconKind::Phone,
                    s.nav_phone,
                    state.screen.nav == NavTab::Phone,
                    ScreenAction::SelectNav(NavTab::Phone),
                    s.tip_nav_phone,
                ),
                tab_item(
                    p,
                    IconKind::Users,
                    s.nav_contacts,
                    contacts_active,
                    contacts_action,
                    s.tip_nav_contacts,
                ),
                tab_item(
                    p,
                    IconKind::Clock,
                    s.nav_history,
                    history_active,
                    history_action,
                    s.tip_nav_history,
                ),
                tab_item(
                    p,
                    IconKind::Parking,
                    s.nav_parking,
                    parking_active,
                    parking_action,
                    s.tip_nav_parking,
                ),
                tab_item(
                    p,
                    IconKind::Settings,
                    s.nav_settings,
                    state.screen.settings_open,
                    ScreenAction::OpenSettings,
                    s.tip_nav_settings,
                ),
            ]
            .spacing(8)
            .width(Length::Fill)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 10])
        .style(move |_| theme::card_style(p)),
    )
    .width(Length::Fill)
    .padding([6, 14])
    .into()
}

fn tab_item<'a>(
    p: Palette,
    kind: IconKind,
    label: &'a str,
    active: bool,
    action: ScreenAction,
    tip: &'a str,
) -> Element<'a, ScreenAction> {
    let color = if active {
        p.accent_text
    } else {
        p.text_secondary
    };

    let btn = button(
        container(
            column![
                icons::icon(kind, 16.0, color),
                text(label).size(11).color(color),
            ]
            .spacing(4)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 6])
    .on_press(action.clone())
    .style(move |_theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            p.accent_soft
        } else if hovered {
            p.card_elevated_bg
        } else {
            p.track_bg
        };

        button::Style {
            background: Some(bg.into()),
            text_color: if active {
                p.accent_text
            } else {
                p.text_primary
            },
            border: Border {
                color: if active {
                    Color {
                        a: 0.55,
                        ..p.accent
                    }
                } else if hovered {
                    p.border_strong
                } else {
                    p.border_subtle
                },
                width: 1.0,
                radius: 13.0.into(),
            },
            ..Default::default()
        }
    });

    theme::with_tooltip(p, keys::button(p, btn, Some(action)), tip)
}
