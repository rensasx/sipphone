//! Toggleable Side Console window: BLF Operator Grid, Address Book, and Call History.

use iced::widget::{Space, button, column, container, mouse_area, row, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};

use crate::screen::{ConsoleTab, ScreenAction, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::{history, parking, user_status};
use app_core::{AppAction, BlfTimerStates, Contact, Presence, Reach};

/// Wide enough for the longest label with two digits, in both languages.
const CONSOLE_TAB_WIDTH: f32 = 86.0;

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let parked = state.app.parked_calls().count();
    let parking = if parked == 0 {
        s.nav_parking.to_owned()
    } else {
        format!("{} {parked}", s.nav_parking)
    };
    let tab_switcher = row![
        console_tab(state, p, ConsoleTab::Contacts, s.nav_contacts.to_owned()),
        console_tab(state, p, ConsoleTab::History, s.nav_history.to_owned()),
        console_tab(state, p, ConsoleTab::Parking, parking),
    ]
    .spacing(6);

    let title_bar = container(
        row![
            Space::new().width(62),
            text("Console").size(13).color(p.text_primary),
            Space::new().width(Length::Fill),
            tab_switcher,
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([10, 16]);

    let panel_body: Element<'a, ScreenAction> = match state.screen.console_tab {
        ConsoleTab::Contacts => body_view(state, p),
        ConsoleTab::History => history::view(state, p),
        ConsoleTab::Parking => parking::view(state, p),
    };

    column![
        title_bar,
        container(panel_body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 14]),
        Space::new().height(12),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// One tab of the window; its width does not follow the number of parked calls.
fn console_tab<'a>(
    state: ViewState<'a>,
    p: Palette,
    tab: ConsoleTab,
    label: String,
) -> Element<'a, ScreenAction> {
    button(
        text(label)
            .size(11)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(CONSOLE_TAB_WIDTH)
    .padding([5, 4])
    .on_press(ScreenAction::SetConsoleTab(tab))
    .style(theme::nav_button_style(p, state.screen.console_tab == tab))
    .into()
}

/// How many contacts are free and how many are in a call.
fn summary_pill<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let contacts = &state.app.contacts;
    let free = contacts.iter().filter(|c| c.is_free()).count();
    let active = contacts.iter().filter(|c| c.presence.is_in_use()).count();
    let summary = s
        .blf_summary
        .replace("{free}", &free.to_string())
        .replace("{active}", &active.to_string());
    container(text(summary).size(11).color(p.text_secondary))
        .padding([4, 10])
        .style(move |_| theme::pill_badge_style(p.track_bg, p.border_subtle, p.text_secondary))
        .into()
}

/// Address Book & inline BLF body used both in the Console window and inline on mobile.
#[cfg_attr(not(any(target_os = "ios", target_os = "android")), allow(dead_code))]
pub fn body_view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);

    let dir_header = row![
        text(s.contacts_title).size(14).color(p.text_primary),
        Space::new().width(Length::Fill),
        button(text("★ Fav").size(11))
            .padding([5, 9])
            .on_press(ScreenAction::ToggleFavoritesOnly)
            .style(theme::nav_button_style(p, state.screen.favorites_only)),
        button(text(s.contacts_add_btn).size(11))
            .padding([5, 10])
            .on_press(ScreenAction::ToggleAddContactForm)
            .style(theme::solid_button_style(p.accent, p.on_accent)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let search = text_input(s.contacts_search_ph, &state.screen.contact_search)
        .on_input(ScreenAction::ContactSearchChanged)
        .padding([8, 10])
        .size(12)
        .style(theme::input_style(p));

    let mut dir_col = column![dir_header].spacing(10);
    if state.app.show_blf
        && let Some(line) = state.app.current_line()
    {
        // BLF is asked from the selected line's PBX, so say which line that is.
        dir_col = dir_col.push(
            row![
                text(format!("{} {}", s.blf_from_line, line.label))
                    .size(10)
                    .color(p.text_muted)
                    .width(Length::Fill),
                summary_pill(state, p, s),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    if state.is_transferring() {
        dir_col = dir_col.push(text(s.transfer_pick_hint).size(11).color(p.accent_text));
    }
    dir_col = dir_col.push(search);

    if state.screen.show_add_contact {
        dir_col = dir_col.push(contact_form(state, p, s, ScreenAction::SaveNewContact));
    }

    let contacts = state.filtered_contacts();
    let list_el: Element<'a, ScreenAction> = if contacts.is_empty() {
        container(text(s.contacts_empty).size(12).color(p.text_muted))
            .width(Length::Fill)
            .padding([20, 10])
            .align_x(Alignment::Center)
            .into()
    } else {
        let mut rows = column![].spacing(6);
        for c in contacts {
            if state.screen.edit_contact == Some(c.id) {
                // The editor replaces the row, so the contact is edited where it is listed.
                rows = rows.push(contact_form(state, p, s, ScreenAction::SaveContactEdit));
                continue;
            }
            let confirming = state.screen.confirm_delete_contact == Some(c.id);
            let mut entry = mouse_area(directory_row(state, c, confirming, p, s));
            if state.is_transferring() {
                entry = entry.on_double_click(ScreenAction::App(AppAction::ExecuteTransfer(
                    c.number.clone(),
                )));
            }
            rows = rows.push(entry);
        }
        theme::thin_scrollable(p, rows, Length::Fill, 6.0)
    };

    dir_col = dir_col.push(list_el);

    let dir_section = container(dir_col)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(14)
        .style(move |_| theme::card_style(p));

    dir_section.into()
}

/// Name and number inputs with an explicit Cancel and Save, shared by the add form and the in-place editor.
/// Enter in either input saves.
fn contact_form<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
    save: ScreenAction,
) -> Element<'a, ScreenAction> {
    let can_save = !state.screen.new_contact_name.trim().is_empty()
        && !state.screen.new_contact_number.trim().is_empty();
    let on_save = can_save.then(|| save.clone());
    let mut save_btn = button(text(s.contacts_save_btn).size(12))
        .padding([7, 14])
        .style(theme::solid_button_style(p.success, Color::WHITE));
    if let Some(action) = on_save.clone() {
        save_btn = save_btn.on_press(action);
    }
    let mut name = text_input(s.contacts_name_ph, &state.screen.new_contact_name)
        .on_input(ScreenAction::NewContactNameChanged)
        .padding([8, 10])
        .size(12)
        .style(theme::input_style(p));
    let mut number = text_input(s.contacts_number_ph, &state.screen.new_contact_number)
        .on_input(ScreenAction::NewContactNumberChanged)
        .padding([8, 10])
        .size(12)
        .style(theme::input_style(p));
    if let Some(action) = on_save {
        name = name.on_submit(action.clone());
        number = number.on_submit(action);
    }
    container(
        column![
            name,
            number,
            row![
                Space::new().width(Length::Fill),
                button(text(s.btn_cancel).size(12))
                    .padding([7, 12])
                    .on_press(ScreenAction::CancelContactForm)
                    .style(theme::action_tile_style(p, false)),
                save_btn,
            ]
            .spacing(6),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding(10)
    .style(move |_| container::Style {
        background: Some(p.track_bg.into()),
        border: Border {
            color: p.border_strong,
            width: 1.0,
            radius: 10.0.into(),
        },
        ..Default::default()
    })
    .into()
}

/// One contact: its lamp and name on the left, what can be done with it on the right.
fn directory_row<'a>(
    state: ViewState<'a>,
    contact: &'a Contact,
    confirming: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let watched = state.app.show_blf && contact.blf_subscribe;
    let ringing = watched && contact.presence == Presence::Ringing;
    let mut content = row![].spacing(8).align_y(Alignment::Center);
    // The names give way to the buttons, however long an address is.
    let whole = text::Wrapping::WordOrGlyph;
    let name = text(&contact.name).size(12).color(p.text_primary);
    let mut names = column![name.wrapping(whole)].spacing(2).width(Length::Fill);
    let number = text(&contact.number).size(10).color(p.text_muted);
    let number = number.wrapping(whole);
    if watched {
        let (lamp_color, status_color, status) = blf_visuals(contact, state.app.blf_timers, p, s);
        content = content.push(container(theme::status_dot(9.0, lamp_color)).padding(4));
        let status = text(format!("· {status}")).size(10).color(status_color);
        names = names.push(row![number, status].spacing(5).wrap().vertical_spacing(1));
    } else {
        names = names.push(number);
    }
    let actions = if confirming {
        delete_question(contact, p, s)
    } else {
        contact_actions(state, contact, ringing, p, s)
    };
    content = content.push(names).push(actions);

    container(content)
        .width(Length::Fill)
        .padding([7, 10])
        .style(move |_| container::Style {
            background: Some(p.track_bg.into()),
            border: Border {
                color: if ringing {
                    p.warning
                } else {
                    Color::TRANSPARENT
                },
                width: if ringing { 1.0 } else { 0.0 },
                radius: 10.0.into(),
            },
            ..Default::default()
        })
        .into()
}

fn delete_question<'a>(
    contact: &'a Contact,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    row![
        button(text(s.contacts_delete_btn).size(11))
            .padding([5, 9])
            .on_press(ScreenAction::App(AppAction::DeleteContact(contact.id)))
            .style(theme::solid_button_style(p.danger, Color::WHITE)),
        button(text(s.btn_cancel).size(11))
            .padding([5, 8])
            .on_press(ScreenAction::CancelDeleteContact)
            .style(theme::action_tile_style(p, false)),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

/// Edit, favourite, the bell of Do Not Disturb, the handset, and delete or the lock.
fn contact_actions<'a>(
    state: ViewState<'a>,
    contact: &'a Contact,
    ringing: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let star_color = if contact.favorite {
        p.warning
    } else {
        p.text_muted
    };
    let favorite = ScreenAction::App(AppAction::ToggleFavoriteContact(contact.id));
    let last: Element<'a, ScreenAction> = if contact.from_pbx {
        // There is nothing of the user's to delete.
        theme::with_tooltip(
            p,
            container(text("×").size(13).color(p.border_strong)).padding([4, 6]),
            s.contacts_from_pbx_tip,
        )
    } else if contact.locked {
        theme::with_tooltip(
            p,
            container(text("🔒").size(11).color(p.text_muted)).padding([4, 5]),
            s.contacts_locked_tip,
        )
    } else {
        button(text("×").size(13))
            .padding([4, 6])
            .on_press(ScreenAction::RequestDeleteContact(contact.id))
            .style(theme::subtle_icon_button_style(p, p.danger))
            .into()
    };
    row![
        theme::with_tooltip(
            p,
            button(text("✎").size(12).color(p.text_muted))
                .padding([4, 6])
                .on_press(ScreenAction::EditContact(contact.id))
                .style(theme::subtle_icon_button_style(p, p.accent_text)),
            s.contacts_edit_tip,
        ),
        button(text("★").size(12).color(star_color))
            .padding([4, 6])
            .on_press(favorite)
            .style(theme::subtle_icon_button_style(p, p.warning)),
        dnd_bell(contact, p, s),
        handset(state, contact, ringing, p, s),
        last,
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .into()
}

/// Lit for a contact who rings also during Do Not Disturb.
fn dnd_bell<'a>(contact: &Contact, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let color = if contact.rings_in_dnd {
        p.accent_text
    } else {
        p.text_muted
    };
    let bell = button(icons::icon(IconKind::Bell, 12.0, color))
        .padding([4, 6])
        .on_press(ScreenAction::App(AppAction::ToggleRingsInDnd(contact.id)))
        .style(theme::subtle_icon_button_style(p, p.accent_text));
    theme::with_tooltip(p, bell, s.dnd.tip_rings)
}

/// During a call the green handset transfers; when a BLF contact rings, it picks the call up.
/// It is disabled while the phone is busy with another call.
fn handset<'a>(
    state: ViewState<'a>,
    contact: &'a Contact,
    ringing: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let (number, contact_name) = (contact.number.clone(), Some(contact.name.clone()));
    let transferring = state.is_transferring();
    let picks_up = ringing && !transferring;
    let free = matches!(state.app.call_state, app_core::CallState::Idle);
    let works = transferring || free || (ringing && state.app.rings_here(&number));
    let (action, color, icon_color) = if transferring {
        (AppAction::ExecuteTransfer(number), p.success, Color::WHITE)
    } else if ringing {
        let pickup = AppAction::PickupBlf {
            number,
            contact_name,
        };
        (pickup, p.warning, theme::ink_on(p.warning))
    } else {
        let dial = AppAction::DialTarget {
            number,
            contact_name,
        };
        (dial, p.dial, p.on_dial)
    };
    let handset = button(icons::icon(IconKind::Phone, 12.0, icon_color))
        .padding([6, 9])
        .on_press_maybe(works.then_some(ScreenAction::App(action)))
        .style(theme::solid_button_style(color, icon_color));
    if picks_up {
        theme::with_tooltip(p, handset, s.tip_pickup_blf)
    } else {
        handset.into()
    }
}

/// The lamp, the colour of its words and the words for a contact: how its phone is doing, and what the
/// person says about it (also used by the transfer list).
pub(crate) fn blf_visuals(
    contact: &Contact,
    timers: BlfTimerStates,
    p: Palette,
    s: &'static Strings,
) -> (Color, Color, String) {
    let (lamp, ink, words) = lamp_visuals(contact, timers, p, s);
    let status = contact.status_now();
    match status.and_then(|status| user_status::told(status, s)) {
        Some(status) => (lamp, ink, format!("{words} · {status}")),
        None => (lamp, ink, words),
    }
}

fn lamp_visuals(
    contact: &Contact,
    timers: BlfTimerStates,
    p: Palette,
    s: &'static Strings,
) -> (Color, Color, String) {
    // An extension the PBX reports as not registered is offline whatever its dialog state says.
    if contact.reach == Reach::Unreachable {
        return (p.text_muted, p.text_muted, s.blf_offline.to_owned());
    }
    if contact.is_in_dnd() {
        return (p.danger, p.danger_text, s.dnd.short.to_owned());
    }
    let note = contact.blf_note.as_deref();
    let (lamp, ink, label) = match contact.presence {
        Presence::Unknown => (p.text_muted, p.text_muted, note.unwrap_or(s.blf_no_data)),
        Presence::Available => (p.success, p.success_text, note.unwrap_or(s.blf_idle)),
        Presence::Ringing => (p.warning, p.warning_text, note.unwrap_or(s.blf_ringing)),
        Presence::Calling => (p.danger, p.danger_text, note.unwrap_or(s.blf_calling)),
        Presence::OnHold => (p.danger, p.danger_text, note.unwrap_or(s.on_hold_label)),
        Presence::Busy => (p.danger, p.danger_text, note.unwrap_or(s.blf_busy)),
    };
    let text = match contact.blf_timer_secs(timers) {
        Some(secs) => format!("{label} {}", app_core::format_duration(secs)),
        None => label.to_owned(),
    };
    (lamp, ink, text)
}
