//! The codecs of a line in their order of preference, with a switch and arrows for each.

use iced::widget::{Space, button, column, row, text};
use iced::{Alignment, Element};

use super::rows::{self, Label};
use crate::screen::ScreenAction;
use crate::ui::i18n::Strings;
use crate::ui::icons::{self, IconKind};
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::toggle;
use app_core::{Codec, LineCodec};

const ARROW_SIZE: f32 = 14.0;

pub(super) fn view<'a>(
    codecs: &'a [LineCodec],
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let last = codecs.len().saturating_sub(1);
    let codec_rows = codecs.iter().enumerate().map(|(place, entry)| {
        let codec = entry.codec;
        let color = if entry.enabled {
            p.text_primary
        } else {
            p.text_muted
        };
        let controls = row![
            arrow(
                p,
                IconKind::ArrowUp,
                s.tip_codec_up,
                (place > 0).then_some(ScreenAction::RaiseDraftCodec(codec)),
            ),
            arrow(
                p,
                IconKind::ArrowDown,
                s.tip_codec_down,
                (place < last).then_some(ScreenAction::LowerDraftCodec(codec)),
            ),
            Space::new().width(4),
            toggle::switch(p, entry.enabled, ScreenAction::ToggleDraftCodec(codec)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let name = format!("{}. {}", place + 1, label(codec));
        rows::row_of(Label::new(p, name).color(color), controls)
    });
    let note = text(s.desc_line_codecs).size(12).color(p.text_secondary);
    column![
        rows::group(p, s.section_line_codecs, codec_rows.collect()),
        note
    ]
    .spacing(8)
    .into()
}

fn label(codec: Codec) -> &'static str {
    match codec {
        Codec::Pcma => "PCMA / G.711a (8 kHz)",
        Codec::Pcmu => "PCMU / G.711u (8 kHz)",
        Codec::G722 => "G.722 (16 kHz Wideband)",
        Codec::Opus => "Opus (48 kHz HD Voice)",
    }
}

/// An arrow without an action is disabled: the first cannot go up, the last cannot go down.
fn arrow<'a>(
    p: Palette,
    icon: IconKind,
    tip: &'static str,
    action: Option<ScreenAction>,
) -> Element<'a, ScreenAction> {
    let color = if action.is_some() {
        p.text_secondary
    } else {
        theme::disabled_text(p)
    };
    theme::with_tooltip(
        p,
        keys::button(
            p,
            button(icons::icon(icon, ARROW_SIZE, color))
                .padding(6)
                .on_press_maybe(action.clone())
                .style(theme::subtle_icon_button_style(p, p.accent_text)),
            action,
        ),
        tip,
    )
}
