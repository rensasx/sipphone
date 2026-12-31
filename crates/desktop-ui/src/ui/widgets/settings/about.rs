//! About: which program and version this is, and what to send to whoever helps with it.

use iced::widget::{column, container, row, text};
use iced::{Alignment, Border, Element};

use super::rows::{self, Label};
use crate::screen::ScreenAction;
use crate::ui::i18n::{APP_NAME, Strings};
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::Palette;

const BADGE_SIZE: f32 = 56.0;
const BADGE_RADIUS: f32 = 14.0;
const GLYPH_SIZE: f32 = 28.0;

pub(super) fn about_section<'a>(p: Palette, s: &'static Strings) -> Vec<Element<'a, ScreenAction>> {
    let info = Label::new(p, s.about_support_info).note(p, s.desc_about_support_info);
    let copy = rows::tile(p, s.btn_copy, ScreenAction::CopySupportInfo);
    let support = vec![rows::row_of(info, copy)];
    vec![
        rows::card(p, vec![program(p, s)]),
        rows::group(p, s.about_support, support),
    ]
}

/// The sign, the name and the version of the program.
fn program<'a>(p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let sign = container(icons::icon(IconKind::Phone, GLYPH_SIZE, p.on_accent))
        .center(BADGE_SIZE)
        .style(move |_| container::Style {
            background: Some(p.accent.into()),
            border: Border {
                radius: BADGE_RADIUS.into(),
                ..Default::default()
            },
            ..Default::default()
        });
    let version = format!("{} {}", s.menu_version, env!("CARGO_PKG_VERSION"));
    let name = column![
        text(APP_NAME).size(20).color(p.text_primary),
        text(version).size(13).color(p.text_secondary),
    ];
    row![sign, name.spacing(2)]
        .spacing(16)
        .align_y(Alignment::Center)
        .padding([14, 0])
        .into()
}
