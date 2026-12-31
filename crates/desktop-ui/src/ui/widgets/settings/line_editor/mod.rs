//! Settings → Lines: the editor of one line, in place of the list.

use iced::widget::{Space, button, column, row, text};
use iced::{Alignment, Color, Element, Length};

use super::rows::{self, Choice, Label};
use super::{HEADER_HEIGHT, scrollable_groups};
use crate::screen::{LineEditorModal, LineEditorTab, ScreenAction};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};

mod calls;
mod dnd;
mod fields;

pub(super) fn line_editor_view<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let draft = &modal.draft;
    let enabled = rows::card(
        p,
        vec![rows::switch(
            p,
            Label::new(p, s.field_line_enabled),
            draft.enabled,
            ScreenAction::ToggleDraftEnabled,
        )],
    );
    let mut groups = vec![enabled];
    groups.extend(if modal.advanced {
        match modal.tab {
            LineEditorTab::Auth => fields::auth(modal, p, s),
            LineEditorTab::Transport => calls::transport(modal, p, s),
            LineEditorTab::CodecsNat => calls::codecs_and_nat(draft, p, s),
        }
    } else {
        fields::simple(modal, p, s)
    });
    column![header(modal, p, s)]
        .push(modal.advanced.then(|| tabs(modal.tab, p, s)))
        .push(scrollable_groups(p, groups))
        .push(footer(modal, p, s))
        .spacing(12)
        .into()
}

fn tabs<'a>(current: LineEditorTab, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let tabs = LineEditorTab::ALL.map(|tab| match tab {
        LineEditorTab::Auth => Choice::tip(tab, s.tab_auth, s.tip_tab_auth),
        LineEditorTab::Transport => Choice::tip(tab, s.tab_transport, s.tip_tab_transport),
        LineEditorTab::CodecsNat => Choice::tip(tab, s.tab_codecs_nat, s.tip_tab_codecs_nat),
    });
    rows::segments(p, current, tabs, |tab| {
        Some(ScreenAction::SelectLineEditorTab(tab))
    })
}

fn header<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let title = if modal.editing_index.is_none() {
        String::from(s.create_line_title)
    } else {
        format!("{} {}", s.edit_line_prefix, modal.draft.label)
    };
    row![
        theme::with_tooltip(
            p,
            rows::tile(p, s.btn_back, ScreenAction::CloseLineModal),
            s.tip_back,
        ),
        text(title)
            .size(18)
            .color(p.text_primary)
            .width(Length::Fill),
        keys::button(
            p,
            button(
                text(if modal.advanced {
                    s.btn_simple
                } else {
                    s.btn_advanced
                })
                .size(11),
            )
            .padding([6, 11])
            .on_press(ScreenAction::ToggleLineEditorAdvanced)
            .style(theme::action_tile_style(p, modal.advanced)),
            Some(ScreenAction::ToggleLineEditorAdvanced),
        ),
    ]
    .spacing(12)
    .height(HEADER_HEIGHT)
    .align_y(Alignment::Center)
    .into()
}

fn footer<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let save_label = if modal.editing_index.is_none() {
        s.btn_create_line
    } else {
        s.btn_save_changes
    };
    let save = modal.is_valid().then_some(ScreenAction::SaveLineModal);
    let (fill, ink) = if save.is_some() {
        (p.accent, p.on_accent)
    } else {
        (p.text_muted, Color::WHITE)
    };
    row![
        Space::new().width(Length::Fill),
        rows::tile(p, s.btn_cancel, ScreenAction::CloseLineModal),
        keys::button(
            p,
            button(text(save_label).size(12))
                .padding([8, 16])
                .on_press_maybe(save.clone())
                .style(theme::solid_button_style(fill, ink)),
            save,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}
