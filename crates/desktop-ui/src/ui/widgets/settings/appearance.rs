//! Settings → Appearance: language, theme, transparency and accent color.

use iced::widget::{button, center, row, stack};
use iced::{Alignment, Border, Element};

use super::rows::{self, Choice, Label};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use app_core::{AccentColor, AppAction, Language, SurfaceOpacity, ThemeMode};

const SWATCH_SIZE: f32 = 20.0;
/// The yellow dot in the middle of the `Sky` swatch.
const SUN_SIZE: f32 = 8.0;

pub(super) fn appearance_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let themes = [
        Choice::new(ThemeMode::System, s.theme_auto),
        Choice::new(ThemeMode::DarkGlass, s.theme_dark),
        Choice::new(ThemeMode::LightFrost, s.theme_light),
    ];
    let opacities = SurfaceOpacity::ALL.map(|opacity| {
        let name = match opacity {
            SurfaceOpacity::Frosted => s.opacity_frosted,
            SurfaceOpacity::Balanced => s.opacity_balanced,
            SurfaceOpacity::Solid => s.opacity_solid,
        };
        Choice::new(opacity, name)
    });
    let language = row![
        icons::flag_svg(state.app.language, 24.0, 16.0),
        rows::picker(p, &Language::ALL[..], state.app.language, |value| {
            ScreenAction::App(AppAction::SetLanguage(value))
        }),
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    vec![rows::card(
        p,
        vec![
            rows::pick(Label::new(p, s.appearance_language), language),
            rows::row_of(
                Label::new(p, s.appearance_surface),
                rows::segments(p, state.app.theme_mode, themes, |mode| {
                    Some(ScreenAction::App(AppAction::SetTheme(mode)))
                }),
            ),
            rows::row_of(
                Label::new(p, s.appearance_opacity),
                rows::segments(p, state.app.surface_opacity, opacities, |opacity| {
                    Some(ScreenAction::App(AppAction::SetSurfaceOpacity(opacity)))
                }),
            ),
            rows::row_of(Label::new(p, s.appearance_accent), swatches(state, p)),
        ],
    )]
}

/// The chosen color has a ring; its room is always there, so nothing moves.
fn swatches<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    let mut swatches = row![].spacing(6);
    let set = |accent| ScreenAction::App(AppAction::SetAccent(accent));
    for accent in AccentColor::ALL {
        let color = theme::accent_color(accent);
        let chosen = state.app.accent == accent;
        let mut dot = stack![theme::status_dot(SWATCH_SIZE, color)];
        if accent == AccentColor::Sky {
            dot = dot.push(center(theme::status_dot(SUN_SIZE, theme::SUN)));
        }
        let swatch = button(dot)
            .padding(4)
            .on_press(set(accent))
            .style(move |_, status| {
                let ring = if chosen {
                    color
                } else if matches!(status, button::Status::Hovered) {
                    p.border_strong
                } else {
                    iced::Color::TRANSPARENT
                };
                button::Style {
                    border: Border {
                        color: ring,
                        width: 2.0,
                        radius: 999.0.into(),
                    },
                    ..Default::default()
                }
            });
        swatches = swatches.push(theme::with_tooltip(p, swatch, accent.label()));
    }
    let at = AccentColor::ALL
        .iter()
        .position(|accent| *accent == state.app.accent);
    let set_at = |at: Option<usize>| {
        at.and_then(|at| AccentColor::ALL.get(at))
            .map(|accent| set(*accent))
            .into_iter()
            .collect()
    };
    let previous = set_at(at.and_then(|at| at.checked_sub(1)));
    let next = set_at(at.map(|at| at + 1));
    keys::choice(p, swatches, previous, next)
}
