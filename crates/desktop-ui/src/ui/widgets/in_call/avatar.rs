//! The round picture of the other side: the first letter of the name in a glowing ring.

use iced::widget::{container, text};
use iced::{Alignment, Border, Color, Element};

use crate::ui::theme::Palette;

/// How large an avatar is drawn.
#[derive(Clone, Copy)]
pub(super) struct Size {
    pub diameter: f32,
    pub letter: f32,
    pub ring: f32,
}

pub(super) fn view<'a, M: 'a>(
    p: Palette,
    title: &str,
    size: Size,
    ring_color: Color,
) -> Element<'a, M> {
    let initial = title
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase()
        .to_string();
    container(text(initial).size(size.letter).color(p.on_accent))
        .width(size.diameter)
        .height(size.diameter)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| container::Style {
            background: Some(p.accent.into()),
            border: Border {
                color: ring_color,
                width: size.ring,
                radius: 999.0.into(),
            },
            ..Default::default()
        })
        .into()
}
