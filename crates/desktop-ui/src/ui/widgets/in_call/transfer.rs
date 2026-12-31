//! Transfer target panel for the In-Call screen.

use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length};

use crate::screen::{InCallPanel, ScreenAction, ViewState};
use crate::ui::i18n;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::console;
use app_core::AppAction;

/// Transfer target: a typed number or an address-book entry, then the button.
pub(super) fn panel<'a>(
    state: ViewState<'a>,
    s: &'static i18n::Strings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let target = state.screen.transfer_input.clone();
    let matches = state.transfer_matches();

    // Desktop with a side window: the address book and history live there (double-click).
    // Mobile or single window: the address book is listed under the input.
    let book: Element<'a, ScreenAction> = if state.app.console_beside() {
        text(s.transfer_pick_hint)
            .size(11)
            .color(p.text_muted)
            .into()
    } else {
        let mut book = column![text(s.transfer_book).size(11).color(p.text_muted)].spacing(4);
        if matches.is_empty() {
            book = book.push(text(s.transfer_no_contacts).size(12).color(p.text_muted));
        }
        for contact in matches {
            let picked = contact.number.eq_ignore_ascii_case(target.trim());
            // Whether the extension is free is what a transfer needs to know: the lamp and its
            // words, as in the address book. Contacts without BLF keep the lamp's place empty.
            let watched = state.app.show_blf && contact.blf_subscribe;
            let (lamp_color, status_color, status) =
                console::blf_visuals(contact, state.app.blf_timers, p, s);
            let lamp: Element<'a, ScreenAction> = if watched {
                theme::status_dot(9.0, lamp_color)
            } else {
                Space::new().width(9).height(9).into()
            };
            let number_line: Element<'a, ScreenAction> = if watched {
                row![
                    text(&contact.number).size(10).color(p.text_muted),
                    text(format!("· {status}")).size(10).color(status_color),
                ]
                .spacing(4)
                .into()
            } else {
                text(&contact.number).size(10).color(p.text_muted).into()
            };
            book = book.push(
                button(
                    row![
                        lamp,
                        column![
                            text(&contact.name).size(12).color(p.text_primary),
                            number_line,
                        ]
                        .spacing(1),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .on_press(ScreenAction::TransferTargetChanged(contact.number.clone()))
                .style(theme::nav_button_style(p, picked)),
            );
        }
        book.into()
    };

    column![
        text_input(s.transfer_placeholder, &state.screen.transfer_input)
            .on_input(ScreenAction::TransferTargetChanged)
            .on_submit(ScreenAction::App(AppAction::ExecuteTransfer(
                target.clone()
            )))
            .padding([9, 12])
            .size(13)
            .style(theme::input_style(p)),
        button(
            container(text(s.transfer_btn).size(12))
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([9, 12])
        .on_press_maybe(
            (!target.trim().is_empty())
                .then_some(ScreenAction::App(AppAction::ExecuteTransfer(target)))
        )
        .style(theme::solid_button_style(p.accent, p.on_accent)),
        button(
            container(text(s.btn_cancel).size(12))
                .width(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([9, 12])
        .on_press(ScreenAction::SetInCallPanel(InCallPanel::Actions))
        .style(theme::action_tile_style(p, false)),
        book,
    ]
    .spacing(8)
    .into()
}
