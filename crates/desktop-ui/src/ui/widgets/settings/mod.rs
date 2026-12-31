//! Settings: the sections on the left, the rows of the chosen one on the right.

mod about;
mod appearance;
mod audio;
mod calls;
mod data;
mod display;
mod line_codecs;
mod line_editor;
mod lines;
mod rows;
mod statuses;

use std::borrow::Cow;

use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

use crate::screen::{ScreenAction, SettingsTab, ViewState};
use crate::ui::i18n::{self, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::keys;
use crate::ui::theme::{self, Palette};

pub const WINDOW_WIDTH: f32 = 860.0;
const SIDEBAR_WIDTH: f32 = 208.0;
/// The macOS window buttons lie over the sidebar.
const SIDEBAR_TOP: f32 = if cfg!(target_os = "macos") {
    44.0
} else {
    16.0
};
/// Room for a notice of three lines, so its coming and going moves nothing.
const HEADER_HEIGHT: f32 = 48.0;
const SIDE_PADDING: f32 = 24.0;
const GROUP_GAP: f32 = 22.0;
/// Keeps the scrollbar off the cards.
const SCROLLBAR_ROOM: f32 = 10.0;

/// Mobile systems have neither folders to choose nor further windows.
const DESKTOP: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// The settings window.
pub fn window_view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    row![sidebar(state, p, s), content(state, p, s, SIDE_PADDING)].into()
}

/// Settings over the phone, where there is only one window.
pub fn embedded_view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let s = i18n::strings(state.app.language);
    let mut tabs = row![].spacing(4);
    for tab in SettingsTab::ALL {
        let current = tab == state.screen.settings_tab;
        let button = button(container(tab_icon(p, tab, current)).center_x(Length::Fill))
            .width(Length::Fill)
            .padding([9, 4])
            .on_press(ScreenAction::SelectSettingsTab(tab))
            .style(theme::nav_button_style(p, current));
        tabs = tabs.push(theme::with_tooltip(p, button, tab_name(tab, s)));
    }
    column![tabs, content(state, p, s, 0.0)].into()
}

fn sidebar<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let sections = SettingsTab::ALL
        .into_iter()
        .filter(|tab| *tab != SettingsTab::About)
        .map(|tab| sidebar_button(state, tab, None, p, s));
    // At the bottom, with the version that people are asked about.
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    let list = column![
        column(sections).spacing(4),
        Space::new().height(Length::Fill),
        sidebar_button(state, SettingsTab::About, Some(version), p, s),
    ];
    // One stop for Tab, as a list is; the arrows go through the sections.
    let current = state.screen.settings_tab;
    let select = |tab: Option<SettingsTab>| {
        tab.map(ScreenAction::SelectSettingsTab)
            .into_iter()
            .collect()
    };
    let list = keys::choice(p, list, select(current.previous()), select(current.next()));
    container(list)
        .width(SIDEBAR_WIDTH)
        .height(Length::Fill)
        .padding(Padding::from([16.0, 12.0]).top(SIDEBAR_TOP))
        .style(move |_| container::Style {
            background: Some(p.track_bg.into()),
            ..Default::default()
        })
        .into()
}

/// The icon and the name of a section, and a detail at the right edge.
fn sidebar_button<'a>(
    state: ViewState<'a>,
    tab: SettingsTab,
    detail: Option<&'static str>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let current = tab == state.screen.settings_tab;
    let name = text(tab_name(tab, s))
        .size(13)
        .color(p.text_primary)
        .width(Length::Fill);
    let detail = detail.map(|detail| text(detail).size(12).color(p.text_secondary));
    button(
        row![tab_icon(p, tab, current), name]
            .push(detail)
            .spacing(10)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([9, 10])
    .on_press(ScreenAction::SelectSettingsTab(tab))
    .style(theme::nav_button_style(p, current))
    .into()
}

fn tab_icon<'a>(p: Palette, tab: SettingsTab, current: bool) -> Element<'a, ScreenAction> {
    let kind = match tab {
        SettingsTab::Lines => IconKind::Phone,
        SettingsTab::Audio => IconKind::Speaker,
        SettingsTab::Calls => IconKind::PhoneCall,
        SettingsTab::Display => IconKind::Monitor,
        SettingsTab::Appearance => IconKind::AutoTheme,
        SettingsTab::Data => IconKind::Database,
        SettingsTab::About => IconKind::Info,
    };
    let color = if current {
        p.accent_text
    } else {
        p.text_secondary
    };
    icons::icon(kind, 17.0, color).into()
}

fn tab_name(tab: SettingsTab, s: &'static Strings) -> &'static str {
    match tab {
        SettingsTab::Lines => s.settings_tab_lines,
        SettingsTab::Audio => s.settings_tab_audio,
        SettingsTab::Calls => s.settings_tab_calls,
        SettingsTab::Display => s.settings_tab_display,
        SettingsTab::Appearance => s.settings_tab_appearance,
        SettingsTab::Data => s.settings_tab_data,
        SettingsTab::About => s.settings_tab_about,
    }
}

/// The chosen section, or the line editor in place of the lines.
fn content<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
    side_padding: f32,
) -> Element<'a, ScreenAction> {
    let tab = state.screen.settings_tab;
    let editor = state
        .screen
        .line_modal
        .as_ref()
        .filter(|_| state.screen.line_editor_shown());
    let page = if let Some(editor) = editor {
        line_editor::line_editor_view(editor, p, s)
    } else {
        let groups = match tab {
            SettingsTab::Lines => lines::lines_section(state, p, s),
            SettingsTab::Audio => audio::audio_section(state, p, s),
            SettingsTab::Calls => calls::calls_section(state, p, s),
            SettingsTab::Display => display::display_section(state, p, s),
            SettingsTab::Appearance => appearance::appearance_section(state, p, s),
            SettingsTab::Data => data::data_section(state, p, s),
            SettingsTab::About => about::about_section(p, s),
        };
        column![header(state, tab, p, s), scrollable_groups(p, groups)]
            .spacing(8)
            .into()
    };
    container(page)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([14.0, side_padding]))
        .into()
}

fn header<'a>(
    state: ViewState<'a>,
    tab: SettingsTab,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    // It may be good or bad news, so its colour claims neither.
    let notice = state.app.settings_notice.as_ref();
    let notice = text(notice.map_or(Cow::Borrowed(""), |n| i18n::notice_text(n, s)))
        .size(12)
        .color(p.text_primary)
        .width(Length::Fill)
        .align_x(Alignment::End)
        .wrapping(text::Wrapping::Word);
    row![
        text(tab_name(tab, s)).size(20).color(p.text_primary),
        notice
    ]
    .push((tab == SettingsTab::Lines).then(|| lines::new_line_button(p, s)))
    .spacing(14)
    .height(HEADER_HEIGHT)
    .align_y(Alignment::Center)
    .into()
}

/// Groups one under another, scrolled when they do not fit.
fn scrollable_groups<'a>(
    p: Palette,
    groups: Vec<Element<'a, ScreenAction>>,
) -> Element<'a, ScreenAction> {
    let content = column(groups)
        .spacing(GROUP_GAP)
        .width(Length::Fill)
        .padding(Padding::ZERO.right(SCROLLBAR_ROOM).bottom(SCROLLBAR_ROOM));
    theme::thin_scrollable(p, content, Length::Fill, 0.0)
}
