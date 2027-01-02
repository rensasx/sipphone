//! What every section of Settings is built from: a titled group of rows, each with its name and
//! explanation on the left and one control on the right.

use std::borrow::{Borrow, Cow};
use std::str::FromStr;

use iced::widget::{Space, button, column, container, pick_list, row, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

use crate::screen::{NumberText, ScreenAction};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::{clock, toggle, volume};
use app_core::{AppAction, DURATION_CHOICES};

pub(super) type Rows<'a> = Vec<Element<'a, ScreenAction>>;

const TEXT_SIZE: f32 = 13.0;
const NOTE_SIZE: f32 = 12.0;
/// Rows with a switch are as high as those with a drop-down.
const ROW_HEIGHT: f32 = 34.0;
const ROW_PADDING: [f32; 2] = [8.0, 0.0];
const GROUP_RADIUS: f32 = 12.0;
/// Between the name of a row and its control.
const CONTROL_GAP: f32 = 16.0;
const CONTROL_PADDING: [f32; 2] = [8.0, 12.0];
const PERCENT_WIDTH: f32 = 46.0;

/// The left side of a row.
pub(super) struct Label<'a> {
    name: Cow<'a, str>,
    color: Color,
    note: Option<(Cow<'a, str>, Color)>,
}

impl<'a> Label<'a> {
    pub(super) fn new(p: Palette, name: impl Into<Cow<'a, str>>) -> Self {
        Self {
            name: name.into(),
            color: p.text_primary,
            note: None,
        }
    }

    /// An explanation under the name.
    pub(super) fn note(self, p: Palette, note: impl Into<Cow<'a, str>>) -> Self {
        self.colored_note(note, p.text_secondary)
    }

    /// Something the user should notice, in place of the explanation.
    pub(super) fn colored_note(mut self, note: impl Into<Cow<'a, str>>, color: Color) -> Self {
        self.note = Some((note.into(), color));
        self
    }

    pub(super) fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    fn view(self) -> Element<'a, ScreenAction> {
        let name = text(self.name).size(TEXT_SIZE).color(self.color);
        let note = self
            .note
            .map(|(note, color)| text(note).size(NOTE_SIZE).color(color));
        column![name].push(note).spacing(2).into()
    }
}

/// A card of rows with a line between them.
pub(super) fn group<'a>(p: Palette, title: &'a str, rows: Rows<'a>) -> Element<'a, ScreenAction> {
    column![
        text(title).size(TEXT_SIZE).color(p.text_secondary),
        card(p, rows)
    ]
    .spacing(8)
    .into()
}

/// The rows of a section that needs no title.
pub(super) fn card(p: Palette, rows: Rows<'_>) -> Element<'_, ScreenAction> {
    let mut list = column![];
    for (place, row) in rows.into_iter().enumerate() {
        if place > 0 {
            list = list.push(divider(p));
        }
        list = list.push(row);
    }
    container(list)
        .width(Length::Fill)
        .padding([2, 16])
        .style(move |_| container::Style {
            background: Some(p.card_bg.into()),
            border: Border {
                color: p.border_subtle,
                width: 1.0,
                radius: GROUP_RADIUS.into(),
            },
            ..Default::default()
        })
        .into()
}

fn divider<'a>(p: Palette) -> Element<'a, ScreenAction> {
    container(Space::new().width(Length::Fill).height(1))
        .style(move |_| container::Style {
            background: Some(p.border_subtle.into()),
            ..Default::default()
        })
        .into()
}

/// A row whose control is as wide as it needs to be.
pub(super) fn row_of<'a>(
    label: impl Into<Element<'a, ScreenAction>>,
    control: impl Into<Element<'a, ScreenAction>>,
) -> Element<'a, ScreenAction> {
    row![
        Space::new().width(0).height(ROW_HEIGHT),
        container(label)
            .width(Length::Fill)
            .padding(Padding::ZERO.right(CONTROL_GAP)),
        control.into(),
    ]
    .align_y(Alignment::Center)
    .padding(ROW_PADDING)
    .into()
}

/// A row whose control takes the right half, so that such controls line up.
fn wide_row<'a>(
    label: Label<'a>,
    control: impl Into<Element<'a, ScreenAction>>,
) -> Element<'a, ScreenAction> {
    row_of(label, container(control).width(Length::Fill))
}

impl<'a> From<Label<'a>> for Element<'a, ScreenAction> {
    fn from(label: Label<'a>) -> Self {
        label.view()
    }
}

/// Without an action the switch is disabled, as is its name.
pub(super) fn switch<'a>(
    p: Palette,
    label: Label<'a>,
    on: bool,
    action: impl Into<Option<ScreenAction>>,
) -> Element<'a, ScreenAction> {
    let action = action.into();
    let label = if action.is_some() {
        label
    } else {
        label.color(p.text_muted)
    };
    row_of(label, toggle::switch_optional(p, on, action))
}

/// A choice of a drop-down with its name in the language of the user.
#[derive(Debug, Clone)]
pub(super) struct Named<T> {
    pub value: T,
    pub name: String,
}

impl<T: PartialEq> PartialEq for Named<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl<T> std::fmt::Display for Named<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

/// How long something lasts, in minutes; one that is not among the choices is offered as well.
pub(super) fn length_picker<'a>(
    p: Palette,
    minutes: u32,
    s: &'static Strings,
    pick: impl Fn(u32) -> ScreenAction + 'a,
) -> Element<'a, ScreenAction> {
    let named = |value| Named {
        value,
        name: clock::length(value, s),
    };
    let mut offered = DURATION_CHOICES.to_vec();
    if !offered.contains(&minutes) {
        offered.push(minutes);
    }
    let offered: Vec<_> = offered.into_iter().map(named).collect();
    picker(p, offered, named(minutes), move |chosen| pick(chosen.value))
}

pub(super) fn picker<'a, T>(
    p: Palette,
    options: impl Borrow<[T]> + 'a,
    chosen: T,
    pick: impl Fn(T) -> ScreenAction + 'a,
) -> Element<'a, ScreenAction>
where
    T: ToString + PartialEq + Clone + 'a,
{
    let (previous, next) = {
        let options: &[T] = options.borrow();
        let at = options.iter().position(|option| *option == chosen);
        let pick_at = |at: Option<usize>| at.and_then(|at| options.get(at)).cloned().map(&pick);
        (
            pick_at(at.and_then(|at| at.checked_sub(1))),
            pick_at(at.map_or(Some(0), |at| at.checked_add(1))),
        )
    };
    let list = pick_list(options, Some(chosen), pick)
        .width(Length::Fill)
        .padding(CONTROL_PADDING)
        .text_size(TEXT_SIZE)
        .style(theme::pick_list_style(p))
        .menu_style(theme::menu_style(p));
    keys::drop_down(p, list, previous, next)
}

/// A drop-down, or one with something beside it.
pub(super) fn pick<'a>(
    label: Label<'a>,
    picker: impl Into<Element<'a, ScreenAction>>,
) -> Element<'a, ScreenAction> {
    wide_row(label, picker)
}

pub(super) fn volume<'a>(
    p: Palette,
    name: &'a str,
    percent: u16,
    set: fn(u16) -> AppAction,
) -> Element<'a, ScreenAction> {
    let shown = text(format!("{percent} %"))
        .size(TEXT_SIZE)
        .color(p.text_secondary)
        .width(PERCENT_WIDTH)
        .align_x(Alignment::End);
    let control = row![volume::slider(p, percent, set), shown]
        .spacing(8)
        .align_y(Alignment::Center);
    wide_row(Label::new(p, name), control)
}

/// One of a few values that are all shown at once.
pub(super) struct Choice<T> {
    pub value: T,
    pub name: &'static str,
    pub tip: Option<&'static str>,
}

impl<T> Choice<T> {
    pub(super) fn new(value: T, name: &'static str) -> Self {
        Self {
            value,
            name,
            tip: None,
        }
    }

    pub(super) fn tip(value: T, name: &'static str, tip: &'static str) -> Self {
        Self {
            value,
            name,
            tip: Some(tip),
        }
    }
}

/// A field that counts only while another setting is on.
pub(super) fn field_if<'a>(
    counts: bool,
    p: Palette,
    (name, typed): (&'static str, &'a str),
    on_change: fn(String) -> ScreenAction,
) -> Element<'a, ScreenAction> {
    if counts {
        field(p, name, typed, on_change)
    } else {
        disabled_field(p, name, typed)
    }
}

/// One segment per choice, the current one lit. Disabled where `set` gives no action.
pub(super) fn segments<'a, T: Copy + PartialEq>(
    p: Palette,
    current: T,
    choices: impl IntoIterator<Item = Choice<T>>,
    set: impl Fn(T) -> Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    let mut track = row![].spacing(2);
    let mut chosen_at = None;
    let mut actions = Vec::new();
    for (at, choice) in choices.into_iter().enumerate() {
        if choice.value == current {
            chosen_at = Some(at);
        }
        actions.push(set(choice.value));
        let segment = button(
            text(choice.name)
                .size(NOTE_SIZE)
                .wrapping(text::Wrapping::None),
        )
        .padding([6, 11])
        .on_press_maybe(set(choice.value))
        .style(theme::segmented_tab_style(p, choice.value == current));
        track = track.push(match choice.tip {
            Some(tip) => theme::with_tooltip(p, segment, tip),
            None => segment.into(),
        });
    }
    // One stop for Tab, like a group of radio buttons; the arrows go through the segments.
    let action_at = |at: Option<usize>| {
        at.and_then(|at| actions.get(at).cloned())
            .flatten()
            .into_iter()
            .collect()
    };
    let previous = action_at(chosen_at.and_then(|at| at.checked_sub(1)));
    let next = action_at(chosen_at.map_or(Some(0), |at| at.checked_add(1)));
    let track = container(track)
        .padding(2)
        .style(move |_| container::Style {
            background: Some(p.track_bg.into()),
            border: Border {
                radius: 11.0.into(),
                ..Default::default()
            },
            ..Default::default()
        });
    keys::choice(p, track, previous, next)
}

/// A plain button of a row; without an action it is disabled.
pub(super) fn tile<'a>(
    p: Palette,
    name: &'a str,
    action: impl Into<Option<ScreenAction>>,
) -> Element<'a, ScreenAction> {
    colored_tile(p, name, p.text_primary, action.into())
}

/// Deletes something for good.
pub(super) fn danger_tile<'a>(
    p: Palette,
    name: &'a str,
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    colored_tile(p, name, p.danger_text, action)
}

fn colored_tile<'a>(
    p: Palette,
    name: &'a str,
    color: Color,
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    let color = if action.is_some() {
        color
    } else {
        theme::disabled_text(p)
    };
    let tile = button(
        text(name)
            .size(NOTE_SIZE)
            .color(color)
            .wrapping(text::Wrapping::None),
    )
    .padding([7, 13])
    .on_press_maybe(action.clone())
    .style(theme::action_tile_style(p, false));
    keys::button(p, tile, action)
}

fn input<'a>(p: Palette, hint: &str, typed: &str) -> text_input::TextInput<'a, ScreenAction> {
    text_input(hint, typed)
        .padding(CONTROL_PADDING)
        .size(TEXT_SIZE)
        .style(theme::input_style(p))
}

pub(super) fn field<'a>(
    p: Palette,
    name: &'a str,
    typed: &'a str,
    on_change: fn(String) -> ScreenAction,
) -> Element<'a, ScreenAction> {
    hinted_field(p, name, typed, "", on_change)
}

/// A `field` that shows, while it is empty, what applies then.
pub(super) fn hinted_field<'a>(
    p: Palette,
    name: &'a str,
    typed: &'a str,
    hint: &'a str,
    on_change: fn(String) -> ScreenAction,
) -> Element<'a, ScreenAction> {
    let input = input(p, hint, typed).on_input(on_change);
    wide_row(Label::new(p, name), keys::field(input, true))
}

/// Shows dots. Without `on_change` it is disabled, like `disabled_field`.
pub(super) fn secret_field<'a>(
    p: Palette,
    name: &'a str,
    typed: &'a str,
    on_change: Option<fn(String) -> ScreenAction>,
) -> Element<'a, ScreenAction> {
    let mut label = Label::new(p, name);
    if on_change.is_none() {
        label = label.color(p.text_muted);
    }
    let input = input(p, "", typed).on_input_maybe(on_change).secure(true);
    wide_row(label, keys::field(input, on_change.is_some()))
}

/// A field that has no effect as things are now: another setting switches it off, or the engine does
/// not have the feature yet.
pub(super) fn disabled_field<'a>(
    p: Palette,
    name: &'a str,
    typed: &'a str,
) -> Element<'a, ScreenAction> {
    let input = keys::field(input(p, "", typed), false);
    wide_row(Label::new(p, name).color(p.text_muted), input)
}

/// A number that may stay empty: the hint shows what applies then. The name turns red while the
/// typed number cannot be used.
pub(super) fn number_field<'a, T: FromStr + ToString>(
    p: Palette,
    name: &'a str,
    typed: &'a NumberText<T>,
    default: impl ToString,
    on_change: fn(String) -> ScreenAction,
) -> Element<'a, ScreenAction> {
    let mut label = Label::new(p, name);
    if !typed.is_valid() {
        label = label.color(p.danger_text);
    }
    let input = input(p, &default.to_string(), typed.text()).on_input(on_change);
    wide_row(label, keys::field(input, true))
}
