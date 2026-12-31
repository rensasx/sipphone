//! What follows from every action, in every situation: the commands the engine gets, what is written
//! and what is heard. `follows.txt` holds it row by row.

use std::fs;
use std::path::{Path, PathBuf};

use sip_core::{CallEnd, EngineConfig, RegistrationState, SipHandle};
use tokio::runtime::{Builder, Runtime};

use super::super::Job;
use super::*;
use crate::models::CallState;

mod actions;
use actions::all_actions;

/// What goes on when the action comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    NoEngine,
    Idle,
    Dialing,
    Ringing,
    Active,
    /// Another call rings while one runs.
    Waiting,
    /// Another call is on hold.
    Held,
    Conference,
    /// The running call is on hold and the next number is being typed.
    Adding,
}

const PHASES: [Phase; 9] = [
    Phase::NoEngine,
    Phase::Idle,
    Phase::Dialing,
    Phase::Ringing,
    Phase::Active,
    Phase::Waiting,
    Phase::Held,
    Phase::Conference,
    Phase::Adding,
];

const CURRENT: u64 = 10;
const OTHER: u64 = 20;
/// Calls that are over: the one of the newest entry of the history, and the one before.
const NEWEST: u64 = 6;
const BEFORE: u64 = 5;

/// One engine for all rows: its lines lead to a closed port of this computer.
struct Bench {
    dir: PathBuf,
    engine: SipHandle,
    runtime: Runtime,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = format!("sipphone-follows-{name}-{}", std::process::id());
        Self {
            dir: std::env::temp_dir().join(dir),
            engine: SipHandle::start(EngineConfig::default()).expect("engine").0,
            runtime: Builder::new_current_thread().build().expect("runtime"),
        }
    }

    /// An application with two lines, two contacts and two calls in the history, in `phase`.
    fn core(&self, phase: Phase) -> AppCore {
        fs::remove_dir_all(&self.dir).ok();
        fs::create_dir_all(&self.dir).expect("temp dir");
        let (mut core, _) = AppCore::new(Some(self.dir.clone()));
        // Files that are not there may be written.
        for load in [
            core.jobs.load_saved_config(),
            core.jobs.load_saved_lines(),
            core.jobs.of(crate::effect::JobKind::LoadContacts),
        ] {
            self.runtime.block_on(load);
        }
        if phase != Phase::NoEngine {
            core.sip = Some(self.engine.clone());
        }
        core.state.lines = vec![line(1), line(2)];
        core.state.lines[1].enabled = false;
        core.state.lines[0].parking_list = String::from("parking");
        core.state.show_blf = true;
        core.state.expert_mode = true;
        core.state.audio_codecs.auto_answer = true;
        for (name, number) in [("Anna", "1001@127.0.0.1"), ("Bob", "102")] {
            drop(core.handle(AppAction::AddContact {
                name: String::from(name),
                number: String::from(number),
            }));
        }
        drop(core.handle(registered(1)));
        for call_id in [BEFORE, NEWEST] {
            put_incoming(&mut core, call_id);
            send_event(&mut core, ended(call_id, CallEnd::Missed));
        }
        send_event(&mut core, SipEvent::Calls(CallsState::default()));
        self.enter(&mut core, phase);
        core.command_log.clear();
        core.sound_log.clear();
        core
    }

    fn enter(&self, core: &mut AppCore, phase: Phase) {
        match phase {
            Phase::NoEngine | Phase::Idle => return,
            Phase::Dialing => {
                drop(core.handle(dial("104")));
                core.state.call_id = Some(CURRENT);
                send_event(core, calls(&[CURRENT], false));
                return;
            }
            Phase::Ringing => return put_incoming(core, CURRENT),
            _ => {}
        }
        if matches!(phase, Phase::Held | Phase::Conference) {
            put_active(core, OTHER);
        }
        put_incoming(core, CURRENT);
        drop(core.handle(AppAction::AcceptCall));
        send_event(core, answered(CURRENT));
        send_event(core, speakerphone(false));
        match phase {
            Phase::Waiting => {
                send_event(core, incoming(OTHER));
                send_event(core, calls(&[CURRENT, OTHER], false));
            }
            Phase::Held => send_event(core, calls(&[CURRENT, OTHER], false)),
            Phase::Conference => send_event(core, calls(&[CURRENT, OTHER], true)),
            Phase::Adding => drop(core.handle(AppAction::StartAddCall)),
            _ => send_event(core, calls(&[CURRENT], false)),
        }
    }

    /// Runs the jobs one after another; returns what they answered. Recording waits for the end of
    /// the call, and forgetting a password would ask the Keychain.
    fn run(&self, action: &AppAction, jobs: Vec<Job>) -> Vec<String> {
        let skipped = match action {
            AppAction::ToggleRecording => jobs.len(),
            AppAction::DeleteLine(_) => 1,
            _ => 0,
        };
        let jobs = jobs.into_iter().skip(skipped);
        let answers = jobs.flat_map(|job| self.runtime.block_on(job));
        answers.map(|answer| name_of(&answer)).collect()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).ok();
    }
}

fn line(number: usize) -> SipLine {
    let mut line = SipLine::new_template(LineId::from_u128(number as u128), number);
    line.sip_server = String::from("127.0.0.1");
    line.domain = String::from("127.0.0.1");
    line.port = std::num::NonZeroU16::new(9);
    line.username = format!("10{number}");
    line
}

fn registered(line: u128) -> AppAction {
    AppAction::SipEvent(SipEvent::Registration {
        line_id: LineId::from_u128(line),
        state: RegistrationState::Registered,
    })
}

fn dial(number: &str) -> AppAction {
    AppAction::DialTarget {
        number: String::from(number),
        contact_name: None,
    }
}

fn call(call_id: u64, event: CallEvent) -> SipEvent {
    SipEvent::Call { call_id, event }
}

fn incoming(call_id: u64) -> SipEvent {
    let incoming = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: String::from("103"),
        name: None,
        diverted_from: None,
    };
    call(call_id, incoming)
}

fn answered(call_id: u64) -> SipEvent {
    call(call_id, CallEvent::Answered)
}

/// The call can be taken to the loudspeaker, or is there.
fn speakerphone(active: bool) -> SipEvent {
    SipEvent::Speakerphone(sip_core::SpeakerphoneState {
        active,
        available: true,
    })
}

fn ended(call_id: u64, end: CallEnd) -> SipEvent {
    call(call_id, CallEvent::Ended(end))
}

/// The engine has these calls; the first one is the current one.
fn calls(ids: &[u64], conference: bool) -> SipEvent {
    let status = |&call_id: &u64| CallStatus {
        call_id,
        held: !conference && call_id != ids[0],
        muted: false,
        recording: conference,
        conference,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    SipEvent::Calls(CallsState {
        current: ids.first().copied(),
        can_join: ids.len() > 1 && !conference,
        calls: ids.iter().map(status).collect(),
    })
}

/// The name of the variant.
fn name_of(action: &AppAction) -> String {
    let text = format!("{action:?}");
    let end = text.find(|c: char| !c.is_alphanumeric());
    text[..end.unwrap_or(text.len())].to_owned()
}

/// `text` with what stands in the braces after `name` put in short.
fn shortened(mut text: String, name: &str, short: fn(&str) -> String) -> String {
    let start = format!("{name} {{");
    while let Some(from) = text.find(&start) {
        let mut depth = 0;
        let end = text[from..].char_indices().find_map(|(at, c)| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            (c == '}' && depth == 0).then_some(from + at + 1)
        });
        let end = end.expect("a closing brace");
        let new = short(&text[from..end]);
        text.replace_range(from..end, &new);
    }
    text
}

fn command_text(command: &SipCommand) -> String {
    let mut text = match command {
        // Its channel has no name that stays.
        SipCommand::SetRecording {
            call_id,
            sink,
            beep,
        } => format!("SetRecording {call_id} {} beep {beep}", sink.is_some()),
        other => format!("{other:?}"),
    };
    for number in 1..=4 {
        let id = LineId::from_u128(number);
        text = text.replace(&format!("{id:?}"), &format!("#{number}"));
    }
    let label = |line: &str| line.split('"').nth(1).unwrap_or("a line").to_owned();
    text = shortened(text, "SipLine", label);
    text = shortened(text, "AudioChoice", |choice| {
        let names: Vec<&str> = choice.split('"').skip(1).step_by(2).collect();
        let switches = choice.matches("true").count();
        format!("({} {switches})", names.join(", "))
    });
    // The engine numbers the calls of all rows.
    let dialed = text.starts_with("Call {") || text.starts_with("PickupBlf {");
    match text.split_once("call_id: ") {
        Some((start, rest)) if dialed => {
            let rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{start}call_id: new{rest}")
        }
        _ => text,
    }
}

/// The files that are there now.
fn written(dir: &Path) -> Vec<&'static str> {
    let all = ["config.toml", "lines.toml", "contacts.json", "headset.log"];
    let there = all.into_iter().filter(|file| dir.join(file).exists());
    there.collect()
}

/// The calls, the history and the notice as the user sees them.
fn seen(core: &AppCore) -> [String; 3] {
    let state = &core.state;
    let shown = match &state.call_state {
        CallState::Idle => "idle",
        CallState::Dialing { .. } => "dialing",
        CallState::Incoming { .. } => "ringing",
        CallState::Active { .. } => "active",
    };
    let newest = state.history.first().map(|entry| &entry.hangup_reason);
    [
        format!("call {shown} and {} behind", state.other_calls.len()),
        format!("history {} {newest:?}", state.history.len()),
        format!("notice {:?}", state.settings_notice),
    ]
}

/// What follows from `action` in `phase`; empty when nothing does.
fn outcome(bench: &Bench, phase: Phase, action: &AppAction) -> String {
    let mut core = bench.core(phase);
    let before = seen(&core);
    let jobs = core.handle(action.clone());
    let mut parts = Vec::new();
    let after = seen(&core).into_iter().zip(before);
    parts.extend(after.filter_map(|(now, was)| (now != was).then_some(now)));
    let commands = core.command_log.iter().map(command_text);
    parts.extend(commands.map(|command| format!("engine {command}")));
    parts.extend(
        core.sound_log
            .iter()
            .map(|sound| format!("sound {sound:?}")),
    );
    let count = jobs.len();
    let answers = bench.run(action, jobs);
    if count > 0 {
        let files = written(&bench.dir).join(" ");
        parts.push(format!("jobs {count} [{files}] {}", answers.join(" ")));
    }
    parts.join("\n    ").trim_end().to_owned()
}

/// Every action with its number, then each outcome after the phases that have it.
fn table() -> String {
    let bench = Bench::new("table");
    let mut text = String::new();
    for (number, action) in all_actions().iter().enumerate() {
        text += &format!("{number} {}\n", name_of(action));
        let mut outcomes: Vec<(String, Vec<String>)> = Vec::new();
        for phase in PHASES {
            let outcome = outcome(&bench, phase, action);
            let phase = format!("{phase:?}");
            match outcomes.iter_mut().find(|(known, _)| *known == outcome) {
                Some((_, phases)) => phases.push(phase),
                None => outcomes.push((outcome, vec![phase])),
            }
        }
        for (outcome, phases) in outcomes {
            let outcome = if outcome.is_empty() {
                "nothing"
            } else {
                &outcome
            };
            text += &format!("  {}:\n    {outcome}\n", phases.join(" "));
        }
    }
    text
}

/// The whole behaviour, row by row. A change of a row is a change of what the application does.
#[test]
fn from_every_action_follows_what_followed_before() {
    let (now, before) = (table(), include_str!("follows.txt"));
    if now == before {
        return;
    }
    let path = std::env::temp_dir().join("sipphone-follows.txt");
    fs::write(&path, &now).expect("a new file");
    let differs = now
        .lines()
        .zip(before.lines())
        .find(|(now, was)| now != was);
    panic!("not as before: {differs:#?}\nall of it: {}", path.display());
}

/// A new action has to be in the table.
#[test]
fn the_table_has_every_action() {
    let source = include_str!("../../../state/action.rs");
    let body = source
        .split_once("pub enum AppAction {")
        .expect("the enum")
        .1;
    let variants = body.lines().filter_map(|line| {
        let name = line.strip_prefix("    ")?;
        let is_variant = name.starts_with(|c: char| c.is_ascii_uppercase());
        let end = name.find(|c: char| !c.is_alphanumeric())?;
        is_variant.then(|| name[..end].to_owned())
    });
    let shown: Vec<String> = all_actions().iter().map(name_of).collect();
    let missing: Vec<String> = variants.filter(|name| !shown.contains(name)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

/// What would be read at the next start.
fn saved(core: &AppCore) -> [(&'static str, String); 3] {
    let state = &core.state;
    let config = toml::to_string_pretty(&state.to_persisted()).expect("config");
    let lines = toml::to_string_pretty(&state.to_persisted_lines()).expect("lines");
    let contacts = serde_json::to_string(&state.own_contacts()).expect("contacts");
    [
        ("config.toml", config),
        ("lines.toml", lines),
        ("contacts.json", contacts),
    ]
}

/// The file in the words of [`saved`]: on the disk its keys may have another order.
fn read_again(dir: &Path, file: &str) -> Option<String> {
    let text = fs::read_to_string(dir.join(file)).ok()?;
    match file {
        "config.toml" => {
            let config: crate::PersistedConfig = toml::from_str(&text).ok()?;
            toml::to_string_pretty(&config).ok()
        }
        "lines.toml" => {
            let lines: crate::PersistedLines = toml::from_str(&text).ok()?;
            toml::to_string_pretty(&lines).ok()
        }
        _ => {
            let contacts: Vec<crate::Contact> = serde_json::from_str(&text).ok()?;
            serde_json::to_string(&contacts).ok()
        }
    }
}

#[test]
fn every_action_that_changes_a_saved_value_saves_it() {
    let bench = Bench::new("saved");
    let mut changes = 0;
    for action in all_actions() {
        // A slider sends many of these, and `StoreVolumes` at its end; the others have just been read,
        // or follow the default device of the system.
        if matches!(
            action,
            AppAction::SetMicrophoneVolume(_)
                | AppAction::SetSpeakerVolume(_)
                | AppAction::ConfigLoaded(_)
                | AppAction::LinesLoaded(_)
                | AppAction::ContactsLoaded(_)
                | AppAction::SetAudioInventory { .. }
        ) {
            continue;
        }
        for phase in [Phase::NoEngine, Phase::Idle, Phase::Active] {
            let mut core = bench.core(phase);
            let before = saved(&core);
            let jobs = core.handle(action.clone());
            bench.run(&action, jobs);
            for ((file, now), (_, was)) in saved(&core).iter().zip(before) {
                if *now == was {
                    continue;
                }
                changes += 1;
                let on_disk = read_again(&bench.dir, file);
                assert!(
                    on_disk.as_ref() == Some(now),
                    "{phase:?}: {action:?} did not save {file}"
                );
            }
        }
    }
    assert!(changes > 100, "only {changes} changes seen");
}
