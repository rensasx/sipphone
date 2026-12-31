//! Top status bar with native macOS traffic-light spacing, SVG theme toggle, and active line pill.

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::{app_menu, state_chip, toggle};
use app_core::{AppAction, Inbound, LineStatus, SipLine, ThemeMode};

/// Gap between the parts of a line's tile in the line menu (dot, text, check, switch, settings).
const LINE_MENU_GAP: f32 = 8.0;
/// Fixed width of the active-line check, so switches line up whether or not it shows.
const CHECK_WIDTH: f32 = 12.0;
const LINE_MENU_WIDTH: f32 = 380.0;

/// The whole state of a line in one light: green works, red does not, yellow is still finding out.
/// A disabled line has no light.
pub fn line_status_color(line: &SipLine, p: Palette) -> iced::Color {
    match (line.status, line.inbound) {
        _ if !line.enabled => p.text_muted,
        (LineStatus::Offline, _) | (LineStatus::Registered, Inbound::Silent) => p.danger,
        (LineStatus::Connecting, _) | (LineStatus::Registered, Inbound::Checking) => p.warning,
        (LineStatus::Registered, Inbound::Confirmed | Inbound::Unverified) => p.success,
    }
}

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let (dot_color, badge_label) = match state.app.current_line() {
        Some(active_line) => (
            line_status_color(active_line, p),
            format!("{} · {} ▾", active_line.label, active_line.extension),
        ),
        None => (p.text_muted, format!("{} ▾", s.no_sip_line)),
    };

    let line_badge = button(
        row![
            theme::status_dot(7.0, dot_color),
            text(badge_label)
                .size(11)
                .color(if state.screen.line_menu_open {
                    p.accent_text
                } else {
                    p.text_primary
                }),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([5, 10])
    .on_press(ScreenAction::ToggleLineMenu)
    .style(theme::action_tile_style(p, state.screen.line_menu_open));

    let theme_icon = match state.app.theme_mode {
        ThemeMode::System => IconKind::AutoTheme,
        ThemeMode::DarkGlass => IconKind::Moon,
        ThemeMode::LightFrost => IconKind::Sun,
    };

    let theme_tip = match state.app.theme_mode {
        ThemeMode::System => s.tip_theme_auto,
        ThemeMode::DarkGlass => s.tip_theme_dark,
        ThemeMode::LightFrost => s.tip_theme_light,
    };

    let theme_btn = theme::with_tooltip(
        p,
        button(
            container(icons::icon(theme_icon, 14.0, p.text_secondary))
                .width(18)
                .height(18)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .padding([5, 6])
        .on_press(ScreenAction::App(AppAction::CycleThemeMode))
        .style(theme::action_tile_style(p, false)),
        theme_tip,
    );

    let line_badge_tip = theme::with_tooltip(p, line_badge, s.tip_switch_line);

    let mut bar = row![].spacing(6).align_y(Alignment::Center);
    if app_menu::is_enabled() {
        bar = bar.push(app_menu::menu_button(state, p));
    } else {
        // Reserve room for the native macOS traffic-light buttons.
        bar = bar.push(Space::new().width(62));
    }
    bar.push(text(i18n::APP_NAME).size(14).color(p.text_primary))
        .push(Space::new().width(Length::Fill))
        .push(theme_btn)
        .push(line_badge_tip)
        .into()
}

/// Do Not Disturb of one line. Where it holds for the whole phone it is lit, and the display ends it.
fn line_dnd<'a>(
    state: ViewState<'a>,
    index: usize,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let everywhere = state.app.dnd;
    let own = state.app.lines.get(index);
    let own = own.is_some_and(|line| line.dnd.enabled);
    let toggle = ScreenAction::App(AppAction::ToggleLineDnd(index));
    let chip = state_chip::view(
        p,
        s.dnd.short,
        everywhere || own,
        p.danger,
        (!everywhere).then_some(toggle),
    );
    let tip = if everywhere {
        s.dnd.tip_everywhere
    } else {
        s.dnd.tip_line
    };
    theme::with_tooltip(p, chip, tip)
}

/// Top-bar dropdown popover listing every SIP line: pick the active one, switch any on or off, keep it
/// from ringing, open its settings.
/// A disabled line stays in the list (dimmed, not selectable) and the menu stays open on toggle.
pub fn line_menu_popover<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let mut items = column![].spacing(5);

    for (idx, line) in state.app.lines.iter().enumerate() {
        let active = line.enabled && idx == state.app.active_line;
        let (title_color, dot) = if line.enabled {
            (p.text_primary, line_status_color(line, p))
        } else {
            (p.text_muted, p.text_muted)
        };
        // The switch sits inside the line's tile; a press on it is captured before the tile's.
        let enable = theme::with_tooltip(
            p,
            toggle::compact_switch(
                p,
                line.enabled,
                ScreenAction::App(AppAction::ToggleLineEnabled(idx)),
            ),
            if line.enabled {
                s.tip_disable_line
            } else {
                s.tip_enable_line
            },
        );
        let check = container(
            text(if active { "✓" } else { "" })
                .size(12)
                .color(p.accent_text),
        )
        .width(CHECK_WIDTH)
        .align_x(Alignment::Center);
        let edit = theme::with_tooltip(
            p,
            button(icons::icon(IconKind::Settings, 14.0, p.text_secondary))
                .padding([5, 6])
                .on_press(ScreenAction::OpenEditLineModal(idx))
                .style(theme::action_tile_style(p, false)),
            s.tip_edit_line,
        );
        let select = button(
            row![
                theme::status_dot(7.0, dot),
                column![
                    text(format!("{} · {}", line.label, line.extension))
                        .size(12)
                        .color(title_color),
                    text(format!(
                        "{} ({})",
                        line.domain,
                        line.transport_in_use().label()
                    ))
                    .size(10)
                    .color(p.text_muted),
                ]
                .spacing(1)
                .width(Length::Fill),
                check,
                line_dnd(state, idx, p, s),
                enable,
                edit,
            ]
            .spacing(LINE_MENU_GAP)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .on_press_maybe(
            line.enabled
                .then_some(ScreenAction::App(AppAction::SelectLine(idx))),
        )
        .style(theme::action_tile_style(p, active));
        items = items.push(select);
    }

    if state.app.lines.is_empty() {
        items = items.push(text(s.no_enabled_lines).size(11).color(p.text_muted));
    }

    let heading = if state.app.has_calls() {
        s.select_next_call_line
    } else {
        s.select_active_line
    };
    let popover = container(
        column![
            text(heading).size(11).color(p.text_muted),
            theme::thin_scrollable(p, items, Length::Shrink, 6.0),
        ]
        .spacing(6),
    )
    .width(LINE_MENU_WIDTH)
    .max_height(260)
    .padding(10)
    .style(move |_| theme::popover_style(p, 14.0));

    container(column![Space::new().height(48), popover])
        .width(Length::Fill)
        .height(Length::Fill)
        .padding([0, 16])
        .align_x(Alignment::End)
        .align_y(Alignment::Start)
        .into()
}
