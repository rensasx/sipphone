//! Do Not Disturb of the line: what a caller hears, and how the PBX learns of it.

use iced::Element;

use super::super::rows::{self, Choice, Label};
use crate::screen::ScreenAction;
use crate::ui::i18n::Strings;
use crate::ui::theme::Palette;
use app_core::{DndAnswer, SipLine};

fn answers<'a>(draft: &SipLine, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let choices = DndAnswer::ALL.map(|answer| {
        let (name, tip) = match answer {
            DndAnswer::Unavailable => ("480", s.dnd.tip_unavailable),
            DndAnswer::Busy => ("486", s.dnd.tip_busy),
            DndAnswer::Decline => ("603", s.dnd.tip_decline),
        };
        Choice::tip(answer, name, tip)
    });
    rows::segments(p, draft.dnd.answer, choices, |answer| {
        Some(ScreenAction::SetDraftDndAnswer(answer))
    })
}

/// The codes count whatever the switches say: they also tell about the one of the whole phone, and take
/// the place of a PBX that cannot keep in step.
pub(super) fn group<'a>(
    draft: &'a SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let dnd = &draft.dnd;
    rows::group(
        p,
        s.dnd.section,
        vec![
            rows::switch(
                p,
                Label::new(p, s.dnd.this_line).note(p, s.dnd.desc_this_line),
                dnd.enabled,
                ScreenAction::ToggleDraftDnd,
            ),
            rows::row_of(
                Label::new(p, s.dnd.answer).note(p, s.dnd.desc_answer),
                answers(draft, p, s),
            ),
            rows::switch(
                p,
                Label::new(p, s.dnd.sync).note(p, s.dnd.desc_sync),
                dnd.sync,
                ScreenAction::ToggleDraftDndSync,
            ),
            rows::field(
                p,
                s.dnd.on_code,
                &dnd.on_code,
                ScreenAction::UpdateDraftDndOnCode,
            ),
            rows::field(
                p,
                s.dnd.off_code,
                &dnd.off_code,
                ScreenAction::UpdateDraftDndOffCode,
            ),
        ],
    )
}
