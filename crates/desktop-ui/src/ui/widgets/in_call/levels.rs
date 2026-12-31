//! Volume and live level of the microphone and the speaker on the call screen. The row has a fixed
//! size and is there from the first ring, so nothing moves when a level changes.

use iced::widget::{Space, column, container, progress_bar, row};
use iced::{Alignment, Color, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::volume;
use app_core::{AppAction, CallState};

const ROW_HEIGHT: f32 = 30.0;
const METER_HEIGHT: f32 = 4.0;
const ICON_SIZE: f32 = 15.0;
/// From here on the sound is close to the loudest the limiter lets through (6 dB).
const LOUD_LEVEL: u8 = 90;

pub(super) fn view<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    if !matches!(state.app.call_state, CallState::Active { .. }) {
        return Space::new().height(ROW_HEIGHT).into();
    }
    let muted = matches!(state.app.call_state, CallState::Active { muted: true, .. });
    let (audio, levels) = (&state.app.audio_codecs, state.app.audio_levels);
    row![
        control(
            p,
            s.microphone_volume,
            if muted {
                IconKind::MicOff
            } else {
                IconKind::Mic
            },
            volume::slider(p, audio.microphone_volume, |percent| {
                AppAction::SetMicrophoneVolume(percent)
            }),
            levels.microphone,
            meter_color(p, levels.microphone, muted),
        ),
        control(
            p,
            s.speaker_volume,
            IconKind::Speaker,
            volume::slider(p, audio.speaker_volume, |percent| {
                AppAction::SetSpeakerVolume(percent)
            }),
            levels.speaker,
            meter_color(p, levels.speaker, false),
        ),
    ]
    .spacing(18)
    .height(ROW_HEIGHT)
    .into()
}

/// Nobody hears a muted microphone, so its level is grey.
fn meter_color(p: Palette, level: u8, muted: bool) -> Color {
    if muted {
        p.text_muted
    } else if level >= LOUD_LEVEL {
        p.warning
    } else {
        p.success
    }
}

fn control<'a>(
    p: Palette,
    tip: &'static str,
    icon: IconKind,
    slider: Element<'a, ScreenAction>,
    level: u8,
    color: Color,
) -> Element<'a, ScreenAction> {
    let meter = progress_bar(0.0..=100.0, f32::from(level))
        .girth(METER_HEIGHT)
        .style(theme::meter_style(p, color));
    theme::with_tooltip(
        p,
        container(
            row![
                icons::icon(icon, ICON_SIZE, p.text_secondary),
                column![slider, meter].spacing(3).width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill),
        tip,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::{AccentColor, SurfaceOpacity};

    #[test]
    fn the_meter_warns_near_the_limit_and_is_grey_when_muted() {
        let p = Palette::from_config(true, AccentColor::Azure, SurfaceOpacity::Balanced);
        assert_eq!(meter_color(p, 50, false), p.success);
        assert_eq!(meter_color(p, LOUD_LEVEL, false), p.warning);
        assert_eq!(meter_color(p, 100, true), p.text_muted);
    }
}
