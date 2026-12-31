//! Settings → Audio: the devices of calls, what is done to their sound, and ringing.

use iced::widget::row;
use iced::{Alignment, Element};

use super::rows::{self, Label};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, AudioCodecSettings, Ringtone, device_itself, is_connected};

pub(super) fn audio_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let audio = &state.app.audio_codecs;
    vec![
        microphone(audio, p, s),
        speaker(audio, p, s),
        ringing(audio, p, s),
    ]
}

fn microphone<'a>(
    audio: &'a AudioCodecSettings,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let title = if audio.mobile_audio_routing {
        s.audio_input_control
    } else {
        s.audio_mic
    };
    let in_use = audio.in_use.as_ref().map(|used| used.microphone.as_str());
    rows::group(
        p,
        title,
        vec![
            rows::pick(
                device_label(&audio.mic_device, &audio.mic_options, in_use, p, s),
                rows::picker(
                    p,
                    audio.mic_options.as_slice(),
                    audio.mic_device.clone(),
                    |device| ScreenAction::App(AppAction::SelectMicDevice(device)),
                ),
            ),
            rows::volume(
                p,
                s.audio_volume,
                audio.microphone_volume,
                AppAction::SetMicrophoneVolume,
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_noise).note(p, s.desc_noise),
                audio.noise_suppression,
                ScreenAction::App(AppAction::ToggleNoiseSuppression),
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_echo).note(p, s.desc_echo),
                audio.echo_cancellation,
                ScreenAction::App(AppAction::ToggleEchoCancellation),
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_gain).note(p, s.desc_gain),
                audio.automatic_gain,
                ScreenAction::App(AppAction::ToggleAutomaticGain),
            ),
        ],
    )
}

fn speaker<'a>(
    audio: &'a AudioCodecSettings,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let title = if audio.mobile_audio_routing {
        s.audio_output_route
    } else {
        s.audio_speaker
    };
    let in_use = audio.in_use.as_ref().map(|used| used.speaker.as_str());
    rows::group(
        p,
        title,
        vec![
            rows::pick(
                device_label(&audio.speaker_device, &audio.speaker_options, in_use, p, s),
                rows::picker(
                    p,
                    audio.speaker_options.as_slice(),
                    audio.speaker_device.clone(),
                    |device| ScreenAction::App(AppAction::SelectSpeakerDevice(device)),
                ),
            ),
            rows::volume(
                p,
                s.audio_volume,
                audio.speaker_volume,
                AppAction::SetSpeakerVolume,
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_prefer_headset).note(p, s.desc_prefer_headset),
                audio.prefer_headset,
                ScreenAction::App(AppAction::TogglePreferHeadset),
            ),
            rows::switch(
                p,
                Label::new(p, s.toggle_new_headset).note(p, s.desc_new_headset),
                audio.prefer_headset && audio.switch_to_new_headset,
                // Without the preference no headset takes over.
                audio
                    .prefer_headset
                    .then_some(ScreenAction::App(AppAction::ToggleSwitchToNewHeadset)),
            ),
            loudspeaker_device(audio, p, s),
        ],
    )
}

fn ringing<'a>(
    audio: &'a AudioCodecSettings,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let ringtone = row![
        rows::picker(p, &Ringtone::ALL[..], audio.ringtone, |ringtone| {
            ScreenAction::App(AppAction::SelectRingtone(ringtone))
        }),
        theme::with_tooltip(
            p,
            rows::tile(
                p,
                s.btn_test_ringtone,
                ScreenAction::App(AppAction::PreviewRingtone)
            ),
            s.tip_test_ringtone,
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    rows::group(
        p,
        s.section_ringing,
        vec![
            rows::pick(Label::new(p, s.audio_ringtone), ringtone),
            ring_device(audio, p, s),
            rows::switch(
                p,
                Label::new(p, s.toggle_ring_both).note(p, s.desc_ring_both),
                audio.ring_on_call_device && audio.ring_device.is_some(),
                // Without a device of its own there is only one.
                audio
                    .ring_device
                    .is_some()
                    .then_some(ScreenAction::App(AppAction::ToggleRingOnCallDevice)),
            ),
        ],
    )
}

/// Says when calls use another device than the chosen one, and why.
fn device_label<'a>(
    chosen: &str,
    options: &[String],
    in_use: Option<&str>,
    p: Palette,
    s: &'static Strings,
) -> Label<'a> {
    let label = Label::new(p, s.audio_device);
    if let Some(used) = in_use.filter(|used| *used != device_itself(chosen)) {
        label.colored_note(s.audio_in_use.replace("{device}", used), p.accent_text)
    } else {
        warn_if_missing(label, chosen, options, p, s)
    }
}

fn warn_if_missing<'a>(
    label: Label<'a>,
    chosen: &str,
    options: &[String],
    p: Palette,
    s: &'static Strings,
) -> Label<'a> {
    if is_connected(chosen, options) {
        label
    } else {
        label.colored_note(s.audio_not_connected, p.warning_text)
    }
}

/// A device to choose, or what is done without one of its own (`None`).
#[derive(Clone, PartialEq)]
struct Place {
    device: Option<String>,
    label: String,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn place_picker<'a>(
    p: Palette,
    without: &'static str,
    devices: &'a [String],
    chosen: Option<&'a String>,
    choose: fn(Option<String>) -> AppAction,
) -> Element<'a, ScreenAction> {
    let place = |device: Option<&String>| Place {
        device: device.cloned(),
        label: device.map_or_else(|| without.to_owned(), Clone::clone),
    };
    let places: Vec<Place> = std::iter::once(None)
        .chain(devices.iter().map(Some))
        .map(place)
        .collect();
    rows::picker(p, places, place(chosen), move |place| {
        ScreenAction::App(choose(place.device))
    })
}

/// Where the Speaker button takes a call.
fn loudspeaker_device<'a>(
    audio: &'a AudioCodecSettings,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    // The first one stands for the default device of the system, which may be the headset. A phone
    // has one loudspeaker, so there is nothing to choose.
    let devices = match audio.speaker_options.as_slice() {
        [_, devices @ ..] if !audio.mobile_audio_routing => devices,
        _ => &[],
    };
    let label = Label::new(p, s.loudspeaker.device);
    let label = match audio.loudspeaker_device.as_deref() {
        Some(chosen) if !is_connected(chosen, devices) => {
            label.colored_note(s.audio_not_connected, p.warning_text)
        }
        _ => label.note(p, s.loudspeaker.desc_device),
    };
    let chosen = audio.loudspeaker_device.as_ref();
    let picker = place_picker(
        p,
        s.loudspeaker.automatic,
        devices,
        chosen,
        AppAction::SelectLoudspeaker,
    );
    rows::pick(label, picker)
}

fn ring_device<'a>(
    audio: &'a AudioCodecSettings,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let devices = audio.speaker_options.as_slice();
    let chosen = audio.ring_device.as_deref().unwrap_or_default();
    let label = Label::new(p, s.audio_ring_device);
    rows::pick(
        warn_if_missing(label, chosen, devices, p, s),
        place_picker(
            p,
            s.audio_ring_same,
            devices,
            audio.ring_device.as_ref(),
            AppAction::SelectRingDevice,
        ),
    )
}
