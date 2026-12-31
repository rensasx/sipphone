//! Settings → Calls: the statuses that the user may choose on the display.

use iced::widget::row;
use iced::{Alignment, Element};

use super::rows::{self, Label, Named};
use crate::screen::{ScreenAction, StatusForm, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::theme::Palette;
use crate::ui::widgets::user_status;
use app_core::{AppAction, SavedStatus, UserActivity};

pub(super) fn group<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let form = state.screen.status_form.as_ref();
    let mut list = Vec::new();
    for (index, status) in state.app.statuses.iter().enumerate() {
        match form.filter(|form| form.index == Some(index)) {
            Some(form) => list.extend(form_rows(form, p, s)),
            None => list.push(status_row(index, status, p, s)),
        }
    }
    match form.filter(|form| form.index.is_none()) {
        Some(form) => list.extend(form_rows(form, p, s)),
        None => list.push(rows::row_of(
            Label::new(p, s.status.new).note(p, s.status.tip),
            rows::tile(p, s.contacts_add_btn, ScreenAction::EditStatus(None)),
        )),
    }
    rows::group(p, s.status.section, list)
}

fn status_row<'a>(
    index: usize,
    status: &'a SavedStatus,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let name = user_status::name(status.activity, &status.text, s);
    let delete = ScreenAction::App(AppAction::DeleteStatus(index));
    let buttons = row![
        rows::tile(p, s.btn_edit, ScreenAction::EditStatus(Some(index))),
        rows::danger_tile(p, s.contacts_delete_btn, Some(delete)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let label = Label::new(p, name).note(p, user_status::details(status, s));
    rows::row_of(label, buttons)
}

/// The rows of the form stand where the status does.
fn form_rows<'a>(form: &'a StatusForm, p: Palette, s: &'static Strings) -> rows::Rows<'a> {
    let status = &form.status;
    let named = |value| Named {
        value,
        name: user_status::activity_name(value, s).to_owned(),
    };
    let activities = rows::picker(
        p,
        UserActivity::ALL.map(named),
        named(status.activity),
        |chosen| ScreenAction::SetStatusActivity(chosen.value),
    );
    let buttons = row![
        rows::tile(p, s.btn_cancel, ScreenAction::CancelStatusForm),
        rows::tile(p, s.contacts_save_btn, ScreenAction::SaveStatusForm),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    vec![
        rows::pick(Label::new(p, s.status.activity), activities),
        rows::field(p, s.status.text, &status.text, ScreenAction::SetStatusText),
        rows::switch(
            p,
            Label::new(p, s.status.with_dnd),
            status.dnd,
            ScreenAction::ToggleStatusDnd,
        ),
        rows::pick(
            Label::new(p, s.status.lasts),
            rows::length_picker(p, status.minutes, s, ScreenAction::SetStatusMinutes),
        ),
        rows::row_of(Label::new(p, ""), buttons),
    ]
}
