//! The connection-quality line of the call screen: a badge with the encryption, the codec, signal bars and, by
//! the setting, a word and the measured loss and jitter. Every part has a fixed size, so nothing around it moves
//! when the call becomes encrypted, a report arrives or the setting changes.

use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Border, Color, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::icons::{self, IconKind};
use crate::ui::theme::{Palette, quality_color};
use app_core::{CallState, CallStatsMode, MediaQuality, QualityLevel, quality_level};

/// Height of the whole line.
pub(super) const ROW_HEIGHT: f32 = 22.0;
const ENCRYPTION_WIDTH: f32 = 68.0;
const CODEC_WIDTH: f32 = 62.0;
const CODEC_ICON_SIZE: f32 = 11.0;
const BARS_WIDTH: f32 = 24.0;
const TEXT_WIDTH: f32 = 90.0;
const DETAIL_CELL_WIDTH: f32 = 130.0;
const DETAIL_ROW_GAP: f32 = 6.0;
/// Height of the detailed block: two rows of a name and a value.
pub(super) const DETAILS_HEIGHT: f32 = 66.0;
const GAP: f32 = 8.0;
const BAR_WIDTH: f32 = 4.0;
const BAR_GAP: f32 = 2.0;
/// Heights of the four bars, shortest first.
const BAR_HEIGHTS: [f32; 4] = [5.0, 8.0, 11.0, 14.0];

/// How many of the four bars are lit.
fn lit_bars(level: Option<QualityLevel>) -> usize {
    match level {
        None => 0,
        Some(QualityLevel::Poor) => 1,
        Some(QualityLevel::Fair) => 2,
        Some(QualityLevel::Good) => 4,
    }
}

pub(super) fn view<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let active = matches!(state.app.call_state, CallState::Active { .. });
    let shown = active && state.app.call_stats != CallStatsMode::Off;
    let level = overall_level(state);

    let encryption = state.app.call_encryption().filter(|_| active);
    let encryption =
        encryption.map(|keys| text(keys.label()).size(10).color(p.success_text).into());
    let codec = state.app.call_codec().filter(|_| active).map(|codec| {
        row![
            icons::icon(IconKind::Sound, CODEC_ICON_SIZE, p.accent_text),
            text(codec.label()).size(10).color(p.text_primary),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    });

    let (bars, label): (Element<'a, ScreenAction>, Element<'a, ScreenAction>) = if shown {
        (
            bars(p, level),
            text(label_of(level, s))
                .size(11)
                .color(p.text_secondary)
                .width(TEXT_WIDTH)
                .into(),
        )
    } else {
        (
            Space::new().width(BARS_WIDTH).into(),
            Space::new().width(TEXT_WIDTH).into(),
        )
    };

    container(
        row![
            badge(ENCRYPTION_WIDTH, encryption, p.success),
            badge(CODEC_WIDTH, codec, p.border_strong),
            bars,
            label
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(ROW_HEIGHT)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

/// A small frame of a fixed width; without content its room stays empty.
fn badge<'a>(
    width: f32,
    content: Option<Element<'a, ScreenAction>>,
    color: Color,
) -> Element<'a, ScreenAction> {
    let Some(content) = content else {
        return Space::new().width(width).into();
    };
    container(content)
        .width(width)
        .align_x(Alignment::Center)
        .padding([2, 0])
        .style(move |_| container::Style {
            border: Border {
                color: Color { a: 0.55, ..color },
                width: 1.0,
                radius: 6.0.into(),
            },
            ..Default::default()
        })
        .into()
}

/// The word for the level, or an ellipsis before the first report.
fn label_of(level: Option<QualityLevel>, s: &'static Strings) -> String {
    match level {
        Some(QualityLevel::Good) => s.quality_good,
        Some(QualityLevel::Fair) => s.quality_fair,
        Some(QualityLevel::Poor) => s.quality_poor,
        None => "…",
    }
    .to_owned()
}

/// The level of the running call: the worst of loss, jitter and round trip.
fn overall_level(state: ViewState<'_>) -> Option<QualityLevel> {
    let quality = state.app.call_quality()?;
    let (loss, jitter) = state.app.rtp_summary()?;
    Some(quality_level(loss, jitter, round_trip_ms(&quality)))
}

fn round_trip_ms(quality: &MediaQuality) -> Option<f64> {
    quality.round_trip_us.map(|us| us as f64 / 1000.0)
}

/// One measurement: its name above, its value below in the colour of its own level.
fn cell<'a>(
    p: Palette,
    label: &'static str,
    value: String,
    level: Option<QualityLevel>,
) -> Element<'a, ScreenAction> {
    column![
        text(label).size(10).color(p.text_muted),
        text(value)
            .size(13)
            .color(level.map_or(p.text_secondary, |level| quality_color(p, level))),
    ]
    .spacing(1)
    .width(DETAIL_CELL_WIDTH)
    .into()
}

/// The detailed view of the call's quality: every measurement with its own colour. Only in the
/// Detailed setting, and then always the same size.
pub(super) fn details<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let active = matches!(state.app.call_state, CallState::Active { .. });
    if !active || state.app.call_stats != CallStatsMode::Detailed {
        return Space::new().height(0).into();
    }
    const UNKNOWN: &str = "—";
    let quality = state.app.call_quality();
    let incoming = state.app.rtp_summary();
    let total = quality.map_or(0, |q| q.received + q.lost);
    let loss_in = incoming.map(|(loss, _)| {
        (
            format!("{loss:.1}% ({}/{total})", quality.map_or(0, |q| q.lost)),
            quality_level(loss, 0.0, None),
        )
    });
    let jitter =
        incoming.map(|(_, jitter)| (format!("{jitter:.1} ms"), quality_level(0.0, jitter, None)));
    let loss_out = quality.and_then(|q| q.far_loss_permille).map(|permille| {
        let pct = f64::from(permille) / 10.0;
        let sent = quality.map_or(0, |q| q.sent);
        let text = match quality.and_then(|q| q.far_lost) {
            Some(far_lost) => format!("{pct:.1}% ({far_lost}/{sent})"),
            None => format!("{pct:.1}%"),
        };
        (text, quality_level(pct, 0.0, None))
    });
    let round_trip = quality
        .as_ref()
        .and_then(round_trip_ms)
        .map(|ms| (format!("{ms:.0} ms"), quality_level(0.0, 0.0, Some(ms))));
    let shown = |label, measured: Option<(String, QualityLevel)>| match measured {
        Some((value, level)) => cell(p, label, value, Some(level)),
        None => cell(p, label, UNKNOWN.to_owned(), None),
    };
    container(
        column![
            row![
                shown(s.detail_loss_in, loss_in),
                shown(s.detail_loss_out, loss_out),
            ]
            .spacing(GAP),
            row![
                shown(s.detail_jitter, jitter),
                shown(s.detail_round_trip, round_trip),
            ]
            .spacing(GAP),
        ]
        .spacing(DETAIL_ROW_GAP),
    )
    .width(Length::Fill)
    .height(DETAILS_HEIGHT)
    .align_x(Alignment::Center)
    .align_y(Alignment::Center)
    .into()
}

/// Four bars of rising height; the lit ones take the level's colour.
fn bars<'a>(p: Palette, level: Option<QualityLevel>) -> Element<'a, ScreenAction> {
    let lit = lit_bars(level);
    let color = level.map_or(p.success, |level| quality_color(p, level));
    let mut bars = row![].spacing(BAR_GAP).align_y(Alignment::End);
    for (i, height) in BAR_HEIGHTS.into_iter().enumerate() {
        let fill = if i < lit { color } else { p.border_strong };
        bars = bars.push(
            container(Space::new())
                .width(BAR_WIDTH)
                .height(height)
                .style(move |_| container::Style {
                    background: Some(fill.into()),
                    border: Border {
                        radius: 1.5.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }),
        );
    }
    column![bars]
        .width(BARS_WIDTH)
        .align_x(Alignment::Center)
        .into()
}
