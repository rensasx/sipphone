//! Compact native-style banner of an incoming call.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Border, Color, Element, Length};

use super::super::avatar;
use super::super::other_calls::with_line;
use super::card;
use crate::screen::ViewState;
use crate::ui::anim;
use crate::ui::i18n;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::Palette;
use app_core::CallState;

/// The banner, with Decline and Answer.
pub fn incoming_popup_view<'a, M: Clone + 'a>(
    state: ViewState<'a>,
    p: Palette,
    on_accept: M,
    on_decline: M,
    on_open_main: M,
) -> Element<'a, M> {
    let s = i18n::strings(state.app.language);
    let (title, subtitle) = match &state.app.call_state {
        CallState::Incoming {
            number,
            contact_name: Some(name),
            ..
        } => (name.as_str(), number.as_str()),
        CallState::Incoming { number, .. } => (number.as_str(), ""),
        _ => (s.incoming_call_label, ""),
    };
    let pulse = anim::pulse_wave(state.screen.anim_epoch, 1.3);
    let size = avatar::Size {
        diameter: 44.0,
        letter: 18.0,
        ring: 2.5,
    };
    let ring = Color {
        a: 0.25 + pulse * 0.45,
        ..p.accent
    };
    let mut info_col = column![
        text(with_line(s.incoming_call_label, state.app.line_of_call()))
            .size(11)
            .color(p.accent_text),
        text(title).size(15).color(p.text_primary),
    ]
    .spacing(2);
    if !subtitle.is_empty() {
        info_col = info_col.push(text(subtitle).size(11).color(p.text_muted));
    }
    let caller_btn = button(
        row![avatar::view(p, title, size, ring), info_col]
            .spacing(12)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .width(Length::Fill)
    .on_press(on_open_main)
    .style(|_, _| button::Style {
        background: None,
        ..Default::default()
    });
    let content = row![
        caller_btn,
        round_call_btn(IconKind::PhoneOff, p.danger, on_decline),
        round_call_btn(IconKind::Phone, p.success, on_accept),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    card(p, content, [12, 16], 20.0)
}

fn round_call_btn<'a, M: Clone + 'a>(icon: IconKind, bg: Color, msg: M) -> Element<'a, M> {
    button(
        container(icons::icon(icon, 17.0, Color::WHITE))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .width(40)
    .height(40)
    .padding(0)
    .on_press(msg)
    .style(move |_, status| {
        let fill = match status {
            button::Status::Hovered => Color { a: 0.86, ..bg },
            button::Status::Pressed => Color { a: 0.72, ..bg },
            _ => bg,
        };
        button::Style {
            background: Some(fill.into()),
            text_color: Color::WHITE,
            border: Border {
                radius: 999.0.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    })
    .into()
}
