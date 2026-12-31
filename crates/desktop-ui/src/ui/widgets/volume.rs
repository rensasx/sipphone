//! The volume slider, in the settings and on the call screen.

use iced::Element;
use iced::widget::slider as iced_slider;

use crate::screen::ScreenAction;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, MAX_VOLUME_PERCENT};

/// Leaves the sound as it is; a double click returns to it.
const NORMAL_PERCENT: u16 = 100;
const STEP_PERCENT: u16 = 5;
const HEIGHT: f32 = 16.0;

/// The volume changes while the slider moves and is saved when it is let go.
pub fn slider<'a>(
    p: Palette,
    percent: u16,
    set: fn(u16) -> AppAction,
) -> Element<'a, ScreenAction> {
    // Each press of an arrow is a change of its own, so it is saved at once.
    let step_to = |percent| {
        vec![
            ScreenAction::App(set(percent)),
            ScreenAction::App(AppAction::StoreVolumes),
        ]
    };
    let lower = (percent > 0).then(|| step_to(percent.saturating_sub(STEP_PERCENT)));
    let higher = (percent < MAX_VOLUME_PERCENT)
        .then(|| step_to((percent + STEP_PERCENT).min(MAX_VOLUME_PERCENT)));
    let slider = iced_slider(0..=MAX_VOLUME_PERCENT, percent, move |percent| {
        ScreenAction::App(set(percent))
    })
    .step(STEP_PERCENT)
    .default(NORMAL_PERCENT)
    .on_release(ScreenAction::App(AppAction::StoreVolumes))
    .height(HEIGHT)
    .style(theme::slider_style(p));
    keys::choice(
        p,
        slider,
        lower.unwrap_or_default(),
        higher.unwrap_or_default(),
    )
}
