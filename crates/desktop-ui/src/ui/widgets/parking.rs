//! The calls parked on the PBX of the selected line, and the way to take one back.

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, CallState, ParkingPlace, format_duration};

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let places = state.app.parking_places();
    let parked = state.app.parked_calls().count();
    let mut header = row![
        text(s.parking_title).size(16).color(p.text_primary),
        Space::new().width(Length::Fill),
    ]
    .align_y(Alignment::Center);
    if let Some(places) = places {
        let taken = format!("{} {parked} / {}", s.parking_taken, places.len());
        header = header.push(text(taken).size(11).color(p.text_secondary));
    }

    let list: Element<'a, ScreenAction> = if parked == 0 {
        let why = if places.is_some() {
            s.parking_empty
        } else {
            s.parking_not_offered
        };
        container(text(why).size(13).color(p.text_muted))
            .width(Length::Fill)
            .padding([28, 12])
            .align_x(Alignment::Center)
            .into()
    } else {
        // A second call cannot be dialed over the one on screen.
        let free = matches!(state.app.call_state, CallState::Idle);
        let calls = state.app.parked_calls();
        let rows = calls.map(|place| parked_row(place, free, p, s));
        theme::thin_scrollable(p, column(rows).spacing(8), Length::Fill, 6.0)
    };

    container(column![header, list].spacing(12))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(14)
        .style(move |_| theme::card_style(p))
        .into()
}

/// The place, how long a call has been seen there, and the button that takes it back.
fn parked_row<'a>(
    place: &'a ParkingPlace,
    free: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let since = place.parked_secs().map(format_duration).unwrap_or_default();
    let take = AppAction::DialTarget {
        number: place.number.clone(),
        contact_name: None,
    };
    let button = button(
        row![
            icons::icon(IconKind::Phone, 12.0, p.on_dial),
            text(s.parking_take).size(11).color(p.on_dial),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([6, 10])
    .on_press_maybe(free.then_some(ScreenAction::App(take)))
    .style(theme::solid_button_style(p.dial, p.on_dial));

    container(
        row![
            icons::icon(IconKind::Parking, 18.0, p.warning),
            text(place.title()).size(14).color(p.text_primary),
            text(since).size(12).color(p.text_secondary),
            Space::new().width(Length::Fill),
            button,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 10])
    .style(move |_| container::Style {
        background: Some(p.track_bg.into()),
        border: iced::Border {
            radius: 10.0.into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .into()
}
