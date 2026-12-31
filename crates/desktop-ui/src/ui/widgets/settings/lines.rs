//! Settings → Lines: the SIP lines and what can be done with each.

use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Element, Length};

use super::rows;
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::{toggle, top_bar};
use app_core::{AppAction, SipLine};

pub(super) fn lines_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    if state.app.lines.is_empty() {
        let none = text(s.no_enabled_lines).size(13).color(p.text_secondary);
        return vec![rows::card(p, vec![container(none).padding([14, 0]).into()])];
    }
    let lines = state.app.lines.iter().enumerate();
    let lines =
        lines.map(|(index, line)| line_row(line, index, index == state.app.active_line, p, s));
    vec![rows::card(p, lines.collect())]
}

pub(super) fn new_line_button<'a>(p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    theme::with_tooltip(
        p,
        keys::button(
            p,
            button(text(s.btn_create).size(13).wrapping(text::Wrapping::None))
                .padding([8, 14])
                .on_press(ScreenAction::OpenNewLineModal)
                .style(theme::solid_button_style(p.accent, p.on_accent)),
            Some(ScreenAction::OpenNewLineModal),
        ),
        s.tip_create_line,
    )
}

/// One line: what it is, how it is doing, and what can be done with it. A click makes it the
/// active one.
fn line_row<'a>(
    line: &'a SipLine,
    index: usize,
    active: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let title_color = if line.enabled {
        p.text_primary
    } else {
        p.text_muted
    };
    let subtitle = text(description(line, s))
        .size(12)
        .color(p.text_secondary)
        .width(Length::Fill)
        .wrapping(text::Wrapping::Word);
    let mut details = column![title_row(line, active, title_color, p, s), subtitle].spacing(3);
    if let Some(reason) = &line.registration_error {
        details = details.push(text(reason).size(12).color(p.danger_text));
    }
    let select = line
        .enabled
        .then_some(ScreenAction::App(AppAction::SelectLine(index)));
    let details = button(details)
        .width(Length::Fill)
        .padding(0)
        .on_press_maybe(select.clone())
        .style(move |_, _| button::Style {
            background: None,
            text_color: title_color,
            ..Default::default()
        });
    rows::row_of(
        keys::button(p, details, select),
        line_actions(line, index, p, s),
    )
}

fn description(line: &SipLine, s: &'static Strings) -> String {
    let or =
        |value: &str, missing: &str| String::from(if value.is_empty() { missing } else { value });
    let domain = or(&line.domain, "No domain");
    if !line.enabled {
        return format!("{} · {domain}", s.label_disabled);
    }
    format!(
        "{} · {domain} ({} · SRTP {})",
        or(&line.display_name, "No display name"),
        line.transport_label(),
        line.srtp.label(),
    )
}

fn title_row<'a>(
    line: &'a SipLine,
    active: bool,
    color: iced::Color,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let title = row![
        theme::status_dot(8.0, top_bar::line_status_color(line, p)),
        text(format!("{} · {}", line.label, line.extension))
            .size(13)
            .color(color),
    ]
    .spacing(7)
    .align_y(Alignment::Center);
    if !active {
        return title.into();
    }
    title
        .push(
            container(text(s.badge_active).size(10).color(p.accent_text))
                .padding([2, 7])
                .style(move |_| container::Style {
                    background: Some(p.accent_soft.into()),
                    border: iced::Border {
                        radius: 999.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
        )
        .into()
}

/// The editor, the delete button and the switch.
fn line_actions<'a>(
    line: &'a SipLine,
    index: usize,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let toggle_tip = if line.enabled {
        s.tip_disable_line
    } else {
        s.tip_enable_line
    };
    let toggle_line = ScreenAction::App(AppAction::ToggleLineEnabled(index));
    let delete = ScreenAction::App(AppAction::DeleteLine(index));
    row![
        theme::with_tooltip(
            p,
            rows::tile(p, s.btn_edit, ScreenAction::OpenEditLineModal(index)),
            s.tip_edit_line,
        ),
        theme::with_tooltip(
            p,
            keys::button(
                p,
                button(text("×").size(15))
                    .padding([4, 9])
                    .on_press(delete.clone())
                    .style(theme::subtle_icon_button_style(p, p.danger)),
                Some(delete),
            ),
            s.tip_delete_line,
        ),
        theme::with_tooltip(p, toggle::switch(p, line.enabled, toggle_line), toggle_tip),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}
