//! What a user can send to whoever helps with the phone: version, lines and sound devices. No
//! passwords, phone numbers or contacts. In English whatever the language of the window is, like
//! the logs, because it is read by support.

use app_core::{APP_NAME, AppState, Inbound, LineStatus, SipLine};

pub fn support_info(app: &AppState) -> String {
    let mut info = format!(
        "{APP_NAME} {} on {} {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    if app.lines.is_empty() {
        info.push_str("No lines\n");
    }
    for (index, line) in app.lines.iter().enumerate() {
        info.push_str(&format!(
            "Line {}: {}, {}\n",
            index + 1,
            line.transport_label(),
            line_state(line),
        ));
    }
    let audio = &app.audio_codecs;
    info.push_str(&format!(
        "Microphone: {}, {} %\nSpeaker: {}, {} %\n",
        audio.mic_device, audio.microphone_volume, audio.speaker_device, audio.speaker_volume,
    ));
    info
}

fn line_state(line: &SipLine) -> String {
    let state = match (line.enabled, line.status, line.inbound) {
        (false, ..) => "switched off",
        (true, LineStatus::Offline, _) => "not registered",
        (true, LineStatus::Connecting, _) => "connecting",
        (true, LineStatus::Registered, Inbound::Silent) => {
            "registered, but requests of the server do not arrive"
        }
        (true, LineStatus::Registered, _) => "registered",
    };
    match &line.registration_error {
        Some(reason) => format!("{state} ({reason})"),
        None => state.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::LineId;

    #[test]
    fn it_tells_the_state_of_the_lines_and_nothing_private() {
        let mut app = AppState::new();
        let mut line = SipLine::new_template(LineId::from_u128(1), 1);
        line.enabled = true;
        line.label = String::from("My office");
        line.extension = String::from("90101");
        line.username = String::from("90101");
        line.password = String::from("hunter2");
        line.turn.password = String::from("turn-secret");
        line.status = LineStatus::Offline;
        line.registration_error = Some(String::from("403 Forbidden"));
        app.lines = vec![line.clone(), line];
        app.lines[1].enabled = false;
        app.lines[1].registration_error = None;

        let info = support_info(&app);
        assert!(info.contains(env!("CARGO_PKG_VERSION")));
        assert!(info.contains("not registered (403 Forbidden)"), "{info}");
        assert!(info.contains("switched off"), "{info}");
        for private in ["hunter2", "turn-secret", "90101", "My office"] {
            assert!(!info.contains(private), "{info}");
        }
    }
}
