//! What the engine has to know besides the calls, worked out from the state: which PBX to follow and
//! how calls behave. Nothing else says these things to the engine.

use std::time::Duration;

use sip_core::{
    AudioChoice, AudioTuning, DoNotDisturb, LineId, LineStatus, PbxList, SipCommand, SipLine,
    UserStatus,
};

use crate::models::{Contact, line_serves};
use crate::state::AppState;

/// A list the PBX keeps and its name there.
type NamedList = (PbxList, String);

/// Everything the engine has to be told besides calls and the registration of lines.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wanted {
    watched: Option<Watched>,
    /// A second incoming call may ring.
    call_waiting: bool,
    /// The incoming calls to refuse.
    do_not_disturb: DoNotDisturb,
    /// What those who watch a line of this phone are told about the user.
    status: Option<UserStatus>,
    /// Answers a sole incoming call by itself with these devices.
    auto_answer: Option<AudioChoice>,
    timers: Timers,
    /// How often to report the statistics of the calls.
    statistics: Option<Duration>,
    tuning: AudioTuning,
}

/// For calls that start from now on.
#[derive(Debug, Clone, PartialEq)]
struct Timers {
    media_timeout_secs: u32,
    session_timer_secs: u32,
}

/// What the PBX of the watched line is asked for.
#[derive(Debug, Clone, PartialEq)]
struct Watched {
    line_id: LineId,
    lists: Vec<NamedList>,
    /// The extensions that no list tells about.
    lamps: Vec<String>,
}

impl Wanted {
    /// `watching` is the line watched until now.
    pub(crate) fn of(state: &AppState, watching: Option<LineId>) -> Self {
        let audio = &state.audio_codecs;
        let line = line_to_watch(state.current_line(), watching);
        Self {
            watched: line.map(|line| Watched {
                line_id: line.id,
                lists: lists_of(line, state.show_blf),
                lamps: lamps_of(line, state.contacts_watched_alone(), state.show_blf),
            }),
            call_waiting: state.call_waiting_now,
            do_not_disturb: state.do_not_disturb(),
            status: state.user_status(),
            auto_answer: audio.auto_answer.then(|| state.audio_choice()),
            timers: Timers {
                media_timeout_secs: state.media_timeout_secs,
                session_timer_secs: state.session_timer_secs,
            },
            statistics: state.statistics_interval(),
            tuning: AudioTuning {
                microphone_percent: audio.microphone_volume,
                speaker_percent: audio.speaker_volume,
                noise_suppression: audio.noise_suppression,
                echo_cancellation: audio.echo_cancellation,
                automatic_gain: audio.automatic_gain,
            },
        }
    }

    /// The commands that take the engine from `told` to this; a new engine was told nothing.
    pub(crate) fn since(&self, told: Option<&Self>, lines: &[SipLine]) -> Vec<SipCommand> {
        let mut commands = Vec::new();
        if self.differs(told, |wanted| &wanted.call_waiting) {
            commands.push(SipCommand::SetCallWaiting {
                enabled: self.call_waiting,
            });
        }
        if self.differs(told, |wanted| &wanted.do_not_disturb) {
            let dnd = self.do_not_disturb.clone();
            commands.push(SipCommand::SetDoNotDisturb(dnd));
        }
        if self.differs(told, |wanted| &wanted.status) {
            commands.push(SipCommand::SetUserStatus(self.status.clone()));
        }
        if self.differs(told, |wanted| &wanted.auto_answer) {
            commands.push(SipCommand::SetAutoAnswer {
                audio: self.auto_answer.clone(),
            });
        }
        if self.differs(told, |wanted| &wanted.timers) {
            commands.push(SipCommand::SetCallTimers {
                media_timeout_secs: self.timers.media_timeout_secs,
                session_timer_secs: self.timers.session_timer_secs,
            });
        }
        if self.differs(told, |wanted| &wanted.statistics) {
            commands.push(SipCommand::SetStatistics {
                every: self.statistics,
            });
        }
        if self.differs(told, |wanted| &wanted.tuning) {
            commands.push(SipCommand::SetAudioTuning(self.tuning));
        }
        commands.extend(self.watch_since(told, lines));
        commands
    }

    fn differs<T: PartialEq>(&self, told: Option<&Self>, part: fn(&Self) -> &T) -> bool {
        told.map(part) != Some(part(self))
    }

    /// First ends what the line that was left is asked for. A removed line is not in `lines`: it is
    /// unregistered, which also ends its subscriptions.
    fn watch_since(&self, told: Option<&Self>, lines: &[SipLine]) -> Vec<SipCommand> {
        let before = told.and_then(|told| told.watched.as_ref());
        let now = self.watched.as_ref();
        let left = before.filter(|before| now.is_none_or(|now| now.line_id != before.line_id));
        let mut commands = Vec::new();
        for watched in left.into_iter().chain(now) {
            let Some(line) = lines.iter().find(|line| line.id == watched.line_id) else {
                continue;
            };
            let (lists_before, lamps_before) = asked_of(before, line.id);
            let (lists, lamps) = asked_of(now, line.id);
            if lists != lists_before {
                let lists = lists.into_iter().flatten().map(|(list, _)| *list);
                commands.push(SipCommand::WatchLists {
                    line: line.clone(),
                    lists: lists.collect(),
                });
            }
            if lamps != lamps_before {
                commands.push(SipCommand::WatchBlf {
                    line: line.clone(),
                    targets: lamps.to_vec(),
                });
            }
        }
        commands
    }

    pub(crate) fn watched_line(&self) -> Option<LineId> {
        self.watched.as_ref().map(|watched| watched.line_id)
    }

    /// The line whose lists are followed, and their names.
    pub(crate) fn lists(&self) -> Option<(LineId, &[NamedList])> {
        let watched = self.watched.as_ref()?;
        Some((watched.line_id, &watched.lists))
    }

    /// The line and the extensions watched one by one through it, if there are any.
    pub(crate) fn lamps(&self) -> Option<(LineId, &[String])> {
        let watched = self.watched.as_ref()?;
        (!watched.lamps.is_empty()).then_some((watched.line_id, &watched.lamps))
    }
}

/// What `watched` asks of this line: the lists, `None` when the line is not watched, and the lamps.
fn asked_of(watched: Option<&Watched>, line_id: LineId) -> (Option<&[NamedList]>, &[String]) {
    match watched {
        Some(watched) if watched.line_id == line_id => (Some(&watched.lists), &watched.lamps),
        _ => (None, &[]),
    }
}

/// The line whose PBX is watched: the selected one, once it is registered. `watching` is the line
/// watched until now. It stays while it registers again by itself: the PBX keeps the subscriptions,
/// and the engine refreshes them when the line is back.
fn line_to_watch(active: Option<&SipLine>, watching: Option<LineId>) -> Option<&SipLine> {
    active.filter(|line| {
        let registered = line.status == LineStatus::Registered;
        line.enabled && (registered || watching == Some(line.id))
    })
}

/// The lists come from the watched line's PBX, like the lamps. Parked calls are shown also when
/// the BLF display is off.
fn lists_of(line: &SipLine, show_blf: bool) -> Vec<NamedList> {
    let extensions = if show_blf { &line.extension_list } else { "" };
    let mut lists = vec![
        (PbxList::Extensions, extensions.trim().to_owned()),
        (PbxList::Parking, line.parking_list.trim().to_owned()),
    ];
    lists.retain(|(_, name)| !name.is_empty());
    lists
}

/// Every BLF contact on the PBX of the watched line. Nobody while the BLF display is off.
fn lamps_of<'a>(
    line: &SipLine,
    contacts: impl IntoIterator<Item = &'a Contact>,
    show_blf: bool,
) -> Vec<String> {
    let mut lamps: Vec<String> = Vec::new();
    for contact in contacts.into_iter().filter(|c| show_blf && c.blf_subscribe) {
        let number = &contact.number;
        let known = lamps.iter().any(|lamp| lamp.eq_ignore_ascii_case(number));
        if !known && line_serves(line, number) {
            lamps.push(number.clone());
        }
    }
    lamps
}

#[cfg(test)]
mod tests;
