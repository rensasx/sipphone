//! The statistics window: everything the engine measured about the call on screen.
//! Every row is always there, so nothing moves when a value appears or changes, and the window is
//! large enough to show them all without scrolling.

mod report;
mod rows;

pub use report::report;

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};

use self::rows::{CopyButton, Line, UNKNOWN, encryption_level, sections};
use crate::screen::{Copied, ScreenAction, ViewState};
use crate::ui::i18n::{self, StatisticsStrings};
use crate::ui::theme::{self, Palette};
use app_core::{AudioEncryption, CallStatistics, QualityLevel};

pub const WINDOW_WIDTH: f32 = 1140.0;
/// How many sections each column holds, left to right; about the same number of rows in each.
const COLUMNS: [usize; 3] = [2, 3, 4];
const GAP: f32 = 10.0;
const ROW_GAP: f32 = 4.0;
const CARD_PADDING: f32 = 10.0;
const BOTTOM: f32 = 12.0;
const COPY_WIDTH: f32 = 116.0;
const ENCRYPTION_WIDTH: f32 = 190.0;
/// Room for the macOS window buttons, which lie over the content.
const WINDOW_BUTTONS_WIDTH: f32 = 62.0;
/// Keeps the scrollbar off the cards.
const SCROLLBAR_ROOM: f32 = 10.0;

/// The window of call `call_id`.
pub fn view<'a>(state: ViewState<'a>, call_id: u64, p: Palette) -> Element<'a, ScreenAction> {
    let s = &i18n::strings(state.app.language).statistics;
    let statistics = state.app.call_statistics(call_id);
    let encryption = statistics.map(|statistics| {
        let encryption = statistics.media.path.encryption;
        let label = match encryption {
            AudioEncryption::Off => s.not_encrypted.to_owned(),
            AudioEncryption::AwaitingKeys => s.awaiting_keys.to_owned(),
            AudioEncryption::On { keys, .. } => format!("{} ({})", s.encrypted, keys.label()),
        };
        (label, encryption_level(encryption))
    });
    let copied = state.screen.copied;
    let words = i18n::strings(state.app.language);
    // The button says what has happened as long as that is what the clipboard holds.
    let copy = |name, what| match copied == Some(what) {
        true => (words.btn_copied, p.success_text),
        false => (name, p.accent_text),
    };
    let party = state.app.call_party(call_id).unwrap_or(UNKNOWN);
    let title_bar = row![
        Space::new().width(WINDOW_BUTTONS_WIDTH),
        text(format!("{} · {party}", s.title))
            .size(13)
            .color(p.text_primary)
            .width(Length::Fill),
        copy_all(
            p,
            copy(s.copy_all, Copied::Statistics(call_id)),
            statistics.map(|_| ScreenAction::CopyStatistics(call_id)),
        ),
        encryption_badge(p, encryption),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let body: Element<'a, ScreenAction> = match statistics {
        // Only an unusually long network error could need the scrollbar.
        Some(statistics) => {
            let (name, color) = copy(words.btn_copy, Copied::CallId(call_id));
            let copy = CopyButton {
                name,
                color,
                action: ScreenAction::CopyCallId(call_id),
            };
            theme::thin_scrollable(p, columns(statistics, copy, s, p), Length::Fill, 0.0)
        }
        None => container(text(s.waiting).size(12).color(p.text_muted))
            .center(Length::Fill)
            .into(),
    };

    column![
        container(title_bar).padding([10, 16]),
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 14]),
        Space::new().height(BOTTOM),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn columns<'a>(
    statistics: &CallStatistics,
    copy: CopyButton,
    s: &StatisticsStrings,
    p: Palette,
) -> Element<'a, ScreenAction> {
    let mut sections = sections(statistics, Some(copy), s).into_iter();
    let mut columns = row![]
        .spacing(GAP)
        .padding(iced::Padding::ZERO.right(SCROLLBAR_ROOM));
    for count in COLUMNS {
        let mut cards = column![].spacing(GAP).width(Length::Fill);
        for (title, lines) in sections.by_ref().take(count) {
            cards = cards.push(card(p, title, lines));
        }
        columns = columns.push(cards);
    }
    columns.into()
}

/// Without a report there is nothing to copy yet.
fn copy_all<'a>(
    p: Palette,
    (name, color): (&'static str, Color),
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    button(text(name).size(12).center().width(Length::Fill))
        .width(COPY_WIDTH)
        .padding([4, 0])
        .style(theme::solid_button_style(p.track_bg, color))
        .on_press_maybe(action)
        .into()
}

/// Filled, so that it reads the same on any background; empty before the first report.
fn encryption_badge<'a>(
    p: Palette,
    encryption: Option<(String, QualityLevel)>,
) -> Element<'a, ScreenAction> {
    let (label, fill, color) = match encryption {
        Some((label, level)) => (label, theme::quality_fill(level), Color::WHITE),
        None => (UNKNOWN.to_owned(), p.track_bg, p.text_secondary),
    };
    container(text(label).size(12).color(color))
        .width(ENCRYPTION_WIDTH)
        .align_x(Alignment::Center)
        .padding([4, 0])
        .style(move |_| theme::pill_badge_style(fill, fill, color))
        .into()
}

fn card<'a>(p: Palette, title: &'static str, lines: Vec<Line>) -> Element<'a, ScreenAction> {
    let mut rows = column![text(title).size(13).color(p.accent_text)].spacing(ROW_GAP);
    for line in lines {
        rows = rows.push(line.view(p));
    }
    container(rows)
        .width(Length::Fill)
        .padding([CARD_PADDING, 12.0])
        .style(move |_| theme::card_style(p))
        .into()
}

#[cfg(test)]
mod tests;
