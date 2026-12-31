//! The status that the user tells everybody: on the display, in its menu, and in words.

use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Alignment, Color, Element, Length};

use super::clock;
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, SavedStatus, UserActivity, UserStatus};

const MENU_WIDTH: f32 = 300.0;
/// Below the button on the display.
const MENU_TOP: f32 = 190.0;
const MENU_HEIGHT: f32 = 380.0;
/// Fixed width of the check, so the names line up whether or not it shows.
const CHECK_WIDTH: f32 = 12.0;

pub fn activity_name(activity: UserActivity, s: &'static Strings) -> &'static str {
    match activity {
        UserActivity::Available => s.status.available,
        UserActivity::Busy => s.status.busy,
        UserActivity::Meeting => s.status.meeting,
        UserActivity::Away => s.status.away,
        UserActivity::Meal => s.status.meal,
        UserActivity::Travel => s.status.travel,
        UserActivity::Vacation => s.status.vacation,
        UserActivity::Other => s.status.other,
    }
}

/// The words of the person, or the activity when there are none.
pub fn name(activity: UserActivity, words: &str, s: &'static Strings) -> String {
    if words.is_empty() {
        activity_name(activity, s).to_owned()
    } else {
        words.to_owned()
    }
}

/// What somebody else says about themselves; `None`: no more than the lamp does.
pub fn told(status: &UserStatus, s: &'static Strings) -> Option<String> {
    let says_nothing = status.activity == UserActivity::Available && status.text.is_empty();
    (!says_nothing).then(|| name(status.activity, &status.text, s))
}

/// Like a lamp: whether a call is welcome.
fn color(activity: UserActivity, has_dnd: bool, p: Palette) -> Color {
    match activity {
        _ if has_dnd => p.danger,
        UserActivity::Available => p.success,
        UserActivity::Busy | UserActivity::Meeting => p.danger,
        _ => p.warning,
    }
}

/// What a status brings besides its name.
pub fn details(status: &SavedStatus, s: &'static Strings) -> String {
    let activity = (!status.text.is_empty()).then(|| activity_name(status.activity, s).to_owned());
    let dnd = status.dnd.then(|| s.dnd.short.to_owned());
    let length = clock::length(status.minutes, s);
    let parts: Vec<String> = activity.into_iter().chain(dnd).chain([length]).collect();
    parts.join(" · ")
}

/// The status that holds now, on the display; a click opens the menu.
pub fn on_display<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let (dot, words, ink) = match &state.app.status {
        Some(status) => {
            let name = name(status.activity, &status.text, s);
            let words = match clock::until(status.until, s) {
                Some(until) => format!("{name} · {until}"),
                None => name,
            };
            let color = color(status.activity, status.has_dnd, p);
            (color, words, p.text_primary)
        }
        None => (p.text_muted, s.status.set.to_owned(), p.text_muted),
    };
    let open = state.screen.status_menu_open;
    let label = row![
        theme::status_dot(7.0, dot),
        text(format!("{words} ▾")).size(11).color(ink),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let button = button(label)
        .padding([4, 10])
        .on_press(ScreenAction::ToggleStatusMenu)
        .style(theme::action_tile_style(p, open));
    theme::with_tooltip(p, button, s.status.tip)
}

fn choice<'a>(
    (dot, name, details): (Color, String, String),
    is_chosen: bool,
    chosen: Option<SavedStatus>,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let check = text(if is_chosen { "✓" } else { "" })
        .size(12)
        .color(p.accent_text);
    let words = column![
        text(name).size(12).color(p.text_primary),
        text(details).size(10).color(p.text_muted),
    ]
    .spacing(1)
    .width(Length::Fill);
    button(
        row![
            theme::status_dot(7.0, dot),
            words,
            container(check).width(CHECK_WIDTH),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7, 10])
    .on_press(ScreenAction::App(AppAction::ChooseStatus(chosen)))
    .style(theme::action_tile_style(p, is_chosen))
    .into()
}

/// The menu of the display: no status, the saved ones, one in own words, and the way to change them.
pub fn popover<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let now = state.app.status.as_ref();
    let none = (
        p.text_muted,
        s.status.none.to_owned(),
        s.status.desc_none.to_owned(),
    );
    let mut list = column![choice(none, now.is_none(), None, p)].spacing(5);
    for saved in &state.app.statuses {
        let looks = (
            color(saved.activity, saved.dnd, p),
            name(saved.activity, &saved.text, s),
            details(saved, s),
        );
        let is_chosen = now.is_some_and(|now| now.is_saved_as(saved));
        list = list.push(choice(looks, is_chosen, Some(saved.clone()), p));
    }
    let own = text_input(s.status.own_words, &state.screen.own_status)
        .on_input(ScreenAction::OwnStatusChanged)
        .on_submit(ScreenAction::TellOwnStatus)
        .padding([8, 10])
        .size(12)
        .style(theme::input_style(p));
    let change = button(text(s.status.change_list).size(11).color(p.text_secondary))
        .padding([5, 8])
        .on_press(ScreenAction::EditStatusList)
        .style(theme::action_tile_style(p, false));
    let menu = container(
        column![
            own,
            theme::thin_scrollable(p, list, Length::Shrink, 6.0),
            change,
        ]
        .spacing(8),
    )
    .width(MENU_WIDTH)
    .max_height(MENU_HEIGHT)
    .padding(10)
    .style(move |_| theme::popover_style(p, 14.0));
    container(column![Space::new().height(MENU_TOP), menu])
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .into()
}
