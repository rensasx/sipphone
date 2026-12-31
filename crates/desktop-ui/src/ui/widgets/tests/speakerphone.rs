//! The Speaker button of a call in each of its states, what is said when it fails, and the choice of
//! the loudspeaker in the settings.

use super::*;
use app_core::{CallNotice, SpeakerphoneState};
use iced_test::Simulator;

const SIZE: iced::Size = iced::Size::new(400.0, 640.0);

fn active_call(language: Language, active: bool, available: bool) -> Both {
    let mut state = Both::new(language);
    state.app.call_id = Some(1);
    state.app.call_state = CallState::Active {
        number: String::from("100"),
        contact_name: None,
        direction: CallDirection::Outgoing,
        elapsed_secs: 12,
        on_hold: false,
        muted: false,
    };
    state.app.speakerphone = SpeakerphoneState { active, available };
    state
}

fn call_screen(state: &Both) -> Simulator<'_, ScreenAction> {
    let view = in_call::view(state.view(), state.palette());
    Simulator::with_size(iced::Settings::default(), SIZE, view)
}

#[test]
fn the_button_works_while_there_is_a_loudspeaker_or_the_call_is_on_it() {
    for language in [Language::En, Language::Lt] {
        let label = i18n::strings(language).ctrl_speaker;
        for (active, available) in [(false, false), (false, true), (true, true)] {
            let state = active_call(language, active, available);
            let mut screen = call_screen(&state);
            screen.click(label).expect("the button");
            let asked: Vec<_> = screen.into_messages().collect();
            let toggled = matches!(
                &asked[..],
                [ScreenAction::App(AppAction::ToggleSpeakerphone)]
            );
            assert_eq!(toggled, available, "{language:?}: {asked:?}");
            assert!(toggled || asked.is_empty(), "{language:?}: {asked:?}");
        }
    }
}

#[test]
fn a_call_on_the_loudspeaker_looks_different() {
    let folder = std::env::temp_dir().join(format!("sipphone-speaker-{}", std::process::id()));
    let looks_as_before = |active| {
        let state = active_call(Language::En, active, true);
        let picture = call_screen(&state).snapshot(&iced::Theme::Dark);
        // The first picture is kept, the others are held against it.
        let is_same = picture
            .expect("a picture")
            .matches_image(folder.join("off"));
        is_same.expect("compared")
    };
    let same = [false, false, true].map(looks_as_before);
    std::fs::remove_dir_all(&folder).ok();
    assert_eq!(same, [true, true, false]);
}

#[test]
fn a_loudspeaker_that_does_not_open_is_told_on_the_call_screen() {
    const TOLD: &str = "The loudspeaker cannot be used: busy";
    let mut state = active_call(Language::Lt, false, true);
    assert!(call_screen(&state).find(TOLD).is_err());
    state.app.call_notice = Some(CallNotice {
        line_id: None,
        text: TOLD.to_owned(),
    });
    call_screen(&state).find(TOLD).expect("the reason");
}

/// What is asked when the entry at this place of the list is chosen in the row of the settings that
/// starts and ends with these texts.
fn choose_in_list(state: &Both, (name, note): (&str, &str), place: u8) -> Vec<ScreenAction> {
    /// As high as the control itself; the list opens right below it.
    const ENTRY: f32 = 33.0;
    let size = iced::Size::new(settings::WINDOW_WIDTH, 2_000.0);
    let view = settings::window_view(state.view(), state.palette());
    let mut window = Simulator::with_size(iced::Settings::default(), size, view);
    let top = window.find(name).expect("the name").bounds().y;
    let note = window.find(note).expect("the note").bounds();
    let middle = (top + note.y + note.height) / 2.0;
    let control = iced::Point::new(settings::WINDOW_WIDTH - 60.0, middle);
    for down in [0.0, f32::from(place + 1) * ENTRY] {
        let position = control + iced::Vector::new(0.0, down);
        window.point_at(position);
        let moved = iced::mouse::Event::CursorMoved { position };
        window.simulate([iced::Event::Mouse(moved)]);
        window.simulate(iced_test::simulator::click());
    }
    window.into_messages().collect()
}

#[test]
fn the_loudspeaker_is_chosen_among_the_connected_speakers() {
    for language in [Language::En, Language::Lt] {
        let mut state = Both::new(language);
        state.screen.settings_tab = SettingsTab::Audio;
        let options = ["System Default (Ear)", "Desk", "Ear"].map(String::from);
        state.app.audio_codecs.speaker_options = options.to_vec();
        let s = &i18n::strings(language).loudspeaker;
        let row = (s.device, s.desc_device);
        let device = |place| match &choose_in_list(&state, row, place)[..] {
            [ScreenAction::App(AppAction::SelectLoudspeaker(device))] => device.clone(),
            other => panic!("{language:?}: {other:?}"),
        };
        // The default device of the system is not among them: it may be the headset.
        let offered = [0, 1, 2].map(device);
        let expected = [None, Some("Desk"), Some("Ear")];
        assert_eq!(offered, expected.map(|name| name.map(str::to_owned)));
    }
}
