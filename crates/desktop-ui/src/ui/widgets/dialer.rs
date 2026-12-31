//! Idle Dialer view: Display Unit + SIP URI input + animated tactile Keypad.

use std::time::Duration;

use iced::widget::{Space, button, column, container, mouse_area, row, stack, text, text_input};
use iced::{Alignment, Border, Element, Length, Point};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::anim;
use crate::ui::i18n;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::display_unit;
use app_core::AppAction;

const KEYPAD_ROWS: [[(&str, &str, char); 3]; 4] = [
    [("1", "", '1'), ("2", "ABC", '2'), ("3", "DEF", '3')],
    [("4", "GHI", '4'), ("5", "JKL", '5'), ("6", "MNO", '6')],
    [("7", "PQRS", '7'), ("8", "TUV", '8'), ("9", "WXYZ", '9')],
    [("*", "", '*'), ("0", "+", '0'), ("#", "", '#')],
];

/// Between two keys of a row in the compact keypad.
pub const COMPACT_KEY_GAP: f32 = 6.0;

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let display = display_unit::view(state, p);

    let mut uri_row = row![
        text_input(s.dialer_placeholder, &state.screen.dial_input)
            .on_input(ScreenAction::DialInputChanged)
            .on_submit(ScreenAction::StartCall)
            .padding([9, 12])
            .size(16)
            .style(theme::input_style(p)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    if !state.screen.dial_input.is_empty() {
        uri_row = uri_row.push(
            button(
                container(text("×").size(15))
                    .width(22)
                    .align_x(Alignment::Center),
            )
            .padding([9, 7])
            .on_press(ScreenAction::ClearDial)
            .style(theme::subtle_icon_button_style(p, p.danger)),
        );
    }

    let uri_bar = mouse_area(container(uri_row).width(Length::Fill).height(40))
        .on_right_press(ScreenAction::OpenDialContextMenu);
    let display = mouse_area(display).on_right_press(ScreenAction::OpenDialContextMenu);
    let pad_col = keypad_grid(
        p,
        state.app.compact_keypad,
        state.app.show_keypad_letters,
        state.screen.pressed_key,
    );

    let bs_flash = key_flash(state.screen.pressed_key, '⌫');
    let bs_icon_color = anim::lerp_color(p.text_primary, p.accent_text, bs_flash);

    let action_row = row![
        button(
            container(
                row![
                    icons::icon(IconKind::Phone, 16.0, p.on_dial),
                    text(s.call_btn).size(15).color(p.on_dial),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::FillPortion(3))
        .padding([12, 16])
        .on_press(ScreenAction::StartCall)
        .style(theme::solid_button_style(p.dial, p.on_dial)),
        button(
            container(icons::icon(IconKind::Backspace, 17.0, bs_icon_color))
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::FillPortion(1))
        .padding([12, 10])
        .on_press(ScreenAction::BackspaceDigit)
        .style(theme::keypad_button_style_animated(p, bs_flash)),
    ]
    .spacing(8);

    let keypad_dock = container(column![pad_col, action_row].spacing(8))
        .width(Length::Fill)
        .padding(10)
        .style(move |_| theme::card_style(p));

    column![display, uri_bar, keypad_dock]
        .spacing(8)
        .height(Length::Fill)
        .into()
}

pub fn keypad_grid<'a>(
    p: Palette,
    compact: bool,
    show_letters: bool,
    pressed_key: Option<(char, std::time::Instant)>,
) -> Element<'a, ScreenAction> {
    let mut pad_col = column![].spacing(6);
    for key_row in KEYPAD_ROWS {
        let mut r = row![].spacing(if compact { COMPACT_KEY_GAP } else { 8.0 });
        for (digit, sub, ch) in key_row {
            let flash = key_flash(pressed_key, ch);
            r = r.push(keypad_key(
                digit,
                if show_letters || ch == '0' { sub } else { "" },
                ch,
                p,
                compact,
                flash,
            ));
        }
        pad_col = pad_col.push(r);
    }
    pad_col.into()
}

fn key_flash(pressed_key: Option<(char, std::time::Instant)>, target: char) -> f32 {
    match pressed_key {
        Some((c, at)) if c == target => anim::decay_ease_out(at, Duration::from_millis(220)),
        _ => 0.0,
    }
}

fn keypad_key<'a>(
    digit: &'a str,
    sub: &'a str,
    ch: char,
    p: Palette,
    compact: bool,
    flash: f32,
) -> Element<'a, ScreenAction> {
    let sub_label = if sub.is_empty() { " " } else { sub };
    let digit_color = anim::lerp_color(p.text_primary, p.accent_text, flash);

    let inner = container(
        column![
            text(digit)
                .size(if compact { 18 } else { 21 })
                .color(digit_color),
            text(sub_label).size(9).color(p.text_secondary),
        ]
        .spacing(1)
        .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center);

    if ch == '0' && !compact {
        let bg = anim::lerp_color(p.card_elevated_bg, p.accent_soft, flash);
        let border_col = anim::lerp_color(p.border_subtle, p.accent, flash);
        return mouse_area(
            container(inner)
                .width(Length::Fill)
                .padding([7, 6])
                .style(move |_| container::Style {
                    background: Some(bg.into()),
                    border: Border {
                        color: border_col,
                        width: 1.0,
                        radius: 14.0.into(),
                    },
                    shadow: iced::Shadow {
                        color: p.shadow_color,
                        offset: iced::Vector::new(0.0, 2.0),
                        blur_radius: 6.0,
                    },
                    ..Default::default()
                }),
        )
        .on_press(ScreenAction::ZeroKeyDown)
        .on_release(ScreenAction::ZeroKeyUp)
        .into();
    }

    button(inner)
        .width(Length::Fill)
        .padding(if compact { [6, 4] } else { [7, 6] })
        .on_press(ScreenAction::PressDigit(ch))
        .style(theme::keypad_button_style_animated(p, flash))
        .into()
}

/// Fallback in-window right-click context menu for platforms without native `NSMenu`/`HMENU`.
pub fn context_menu_popover<'a>(
    state: ViewState<'a>,
    p: Palette,
    pos: Point,
    max_width: f32,
    max_height: f32,
) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let has_input = !state.screen.dial_input.is_empty();
    let menu_x = pos.x.clamp(12.0, (max_width - 210.0).max(12.0));
    let menu_y = pos.y.clamp(12.0, (max_height - 200.0).max(12.0));

    let mut copy_btn = button(text(s.menu_copy).size(12).color(if has_input {
        p.text_primary
    } else {
        p.text_muted
    }))
    .width(Length::Fill)
    .padding([7, 10])
    .style(theme::action_tile_style(p, false));
    if has_input {
        copy_btn = copy_btn.on_press(ScreenAction::CopyDialInput);
    }

    let mut clear_btn = button(text(s.menu_clear).size(12).color(if has_input {
        p.danger_text
    } else {
        p.text_muted
    }))
    .width(Length::Fill)
    .padding([7, 10])
    .style(theme::action_tile_style(p, false));
    if has_input {
        clear_btn = clear_btn.on_press(ScreenAction::ClearDial);
    }

    let mut line_toggles = column![].spacing(3);
    for (idx, line) in state.app.lines.iter().enumerate() {
        let prefix = if line.enabled { "●" } else { "○" };
        let active_mark = if idx == state.app.active_line && line.enabled {
            " ✓"
        } else {
            ""
        };
        line_toggles = line_toggles.push(
            button(
                text(format!(
                    "{prefix} {} · {}{active_mark}",
                    line.label, line.extension
                ))
                .size(11)
                .color(if line.enabled {
                    p.text_primary
                } else {
                    p.text_muted
                }),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .on_press(ScreenAction::App(AppAction::ToggleLineEnabled(idx)))
            .style(theme::action_tile_style(p, idx == state.app.active_line)),
        );
    }

    let menu_card = container(
        column![
            button(text(s.menu_paste).size(12).color(p.text_primary))
                .width(Length::Fill)
                .padding([7, 10])
                .on_press(ScreenAction::PasteToDialer)
                .style(theme::action_tile_style(p, false)),
            button(text(s.menu_paste_call).size(12).color(p.accent_text))
                .width(Length::Fill)
                .padding([7, 10])
                .on_press(ScreenAction::PasteAndCall)
                .style(theme::action_tile_style(p, false)),
            copy_btn,
            clear_btn,
            text(s.menu_lines_toggle).size(10).color(p.text_muted),
            theme::thin_scrollable(p, line_toggles, Length::Shrink, 4.0),
        ]
        .spacing(4),
    )
    .width(196)
    .max_height(320)
    .padding(8)
    .style(move |_| theme::popover_style(p, 12.0));

    let backdrop = mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
        .on_press(ScreenAction::CloseDialContextMenu)
        .on_right_press(ScreenAction::CloseDialContextMenu);

    let positioned = container(column![
        Space::new().height(menu_y),
        row![Space::new().width(menu_x), menu_card],
    ])
    .width(Length::Fill)
    .height(Length::Fill);

    stack![backdrop, positioned]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
