//! The small windows that float over other programs: the incoming call and the call in progress.

use iced::widget::container;
use iced::{Border, Element, Length, Padding, Shadow, Vector};

use crate::ui::theme::Palette;

mod incoming;
mod mini;

pub use incoming::incoming_popup_view;
pub use mini::mini_call_view;

pub const INCOMING_POPUP_WIDTH: f32 = 380.0;
pub const INCOMING_POPUP_HEIGHT: f32 = 104.0;
pub const MINI_CALL_WIDTH: f32 = 436.0;
pub const MINI_CALL_HEIGHT: f32 = 160.0;

/// The raised card that fills such a window.
fn card<'a, M: 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    padding: impl Into<Padding>,
    radius: f32,
) -> Element<'a, M> {
    let card = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(padding)
        .style(move |_| container::Style {
            background: Some(p.card_elevated_bg.into()),
            border: Border {
                color: p.border_strong,
                width: 1.0,
                radius: radius.into(),
            },
            shadow: Shadow {
                color: p.shadow_color,
                offset: Vector::new(0.0, 6.0),
                blur_radius: 18.0,
            },
            ..Default::default()
        });
    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(4)
        .into()
}
