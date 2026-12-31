//! The engine contract: `SipCommand`s in, `SipEvent`s out.

mod audio;
mod dnd;
mod encryption;
mod presence;
mod statistics;
mod status;
mod text;

pub use audio::{AudioLevels, AudioTuning, DeviceNames, MAX_VOLUME_PERCENT, SpeakerphoneState};
pub use dnd::{DndSpan, DoNotDisturb, NoPbxDnd};
pub use encryption::{AudioEncryption, DtlsParties, KeyExchange};
pub use statistics::{
    AudioStatistics, BufferStatistics, CallStatistics, ErrorStatistics, IceCandidate, IceState,
    MediaPath, MediaStatistics, OutsideAddress, ReceivedStatistics, ReportStatistics, SeenBy,
    SentStatistics, SessionRefresh,
};

pub use presence::{Presence, Reach};
pub(crate) use status::tidy;
pub use status::{MAX_STATUS_CHARS, UserActivity, UserStatus};
pub(crate) use text::{MAX_NAME_CHARS, one_line};

use std::time::Duration;

use tokio::sync::mpsc::UnboundedSender;

use crate::LineId;
use crate::line::{Codec, Inbound, SipLine, Transport};

/// The way of every report out of the engine.
pub(crate) type EventSender = UnboundedSender<SipEvent>;

/// Tells the application; without a receiver there is nobody left to tell.
pub(crate) fn tell(events: &EventSender, event: SipEvent) {
    if events.send(event).is_err() {
        tracing::debug!("SIP event receiver is closed");
    }
}

/// Registration progress of one SIP line, reported by the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationState {
    /// A REGISTER is in flight (first attempt or a retry).
    Registering,
    /// The registrar accepted the line; the engine keeps refreshing it.
    Registered,
    /// The registrar or the network rejected the line; the engine retries.
    Failed { reason: String },
    /// The line was deliberately unregistered (disabled or removed).
    Unregistered,
}

/// Asynchronous events the SIP engine sends back to the UI shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SipEvent {
    Registration {
        line_id: LineId,
        state: RegistrationState,
    },
    /// The transport that a line with `Transport::Auto` has found its server over; it registers next.
    TransportFound {
        line_id: LineId,
        transport: Transport,
    },
    /// What is known about the way back, from the PBX to us, on a registered line.
    Inbound { line_id: LineId, inbound: Inbound },
    /// Whether a watched extension can be reached, from its presence.
    Reachability {
        line_id: LineId,
        target: String,
        reach: Reach,
        /// What the person says about themselves.
        status: Option<UserStatus>,
    },
    /// Message Waiting Indication (RFC 3842) voicemail status for `line_id`.
    Mwi {
        line_id: LineId,
        waiting: bool,
        new_messages: u32,
        old_messages: u32,
    },
    /// A PBX reported the lamp state of a watched extension (`user@host`).
    /// `note` explains why a lamp is `Unknown` (subscription refused, no answer).
    Blf {
        /// The line whose PBX reported it.
        line_id: LineId,
        target: String,
        presence: Presence,
        note: Option<String>,
    },
    /// What a list of the PBX (`SipCommand::WatchLists`) says about its members.
    List {
        line_id: LineId,
        list: PbxList,
        update: ListUpdate,
    },
    /// An incoming call that never rang here: it was refused at once. It gets no `call_id` and no
    /// other event.
    Refused {
        line_id: LineId,
        number: String,
        name: Option<String>,
        /// As in [`CallEvent::Incoming`].
        diverted_from: Option<String>,
        why: Refusal,
    },
    /// How `SipCommand::DialFeatureCode` went; exactly one for each. The error says why the PBX did not
    /// take the code.
    FeatureCode {
        line_id: LineId,
        code: String,
        outcome: Result<(), String>,
    },
    /// Whether Do Not Disturb is on at the PBX of a line with `DndSettings::sync`: whenever it changes
    /// there, whoever has changed it, and after each `SipCommand::SetPbxDnd`. What the PBX says counts,
    /// also when it is not what was asked for.
    PbxDnd {
        line_id: LineId,
        state: Result<bool, NoPbxDnd>,
    },
    /// Which calls the engine runs and what each of them is doing. Sent after every change; it is
    /// the only truth about the current, held, muted and recorded calls, so a shell never works
    /// these out itself.
    Calls(CallsState),
    /// How loud the microphone and the speaker are. About ten times a second while a call uses the
    /// audio devices, and only when it changes; the last one is silence.
    AudioLevels(AudioLevels),
    /// The answer to `SipCommand::FindAudioDevices`; `None` when there are no devices.
    AudioDevices(Option<DeviceNames>),
    /// Whether call audio is routed to the loudspeaker, and whether switching is possible right now.
    Speakerphone(SpeakerphoneState),
    /// The loudspeaker or the devices before it did not open. The call goes on where it was, or, when
    /// the loudspeaker itself stopped working, on the devices it had without it.
    SpeakerphoneFailed { reason: String },
    /// The engine stopped on its own and nothing it reported before is true any more. A shell
    /// drops its handle and may start a new engine.
    Stopped { reason: String },
    /// Progress of a call. `call_id` is the id `SipCommand::Call` carried, or one the engine
    /// chose for an incoming call; events of a call the UI already left are ignored by id.
    Call { call_id: u64, event: CallEvent },
}

/// A list the PBX keeps (RFC 4662), so nobody has to type its members into the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PbxList {
    /// The extensions of the PBX (`SipLine::extension_list`).
    Extensions,
    /// The places for parked calls (`SipLine::parking_list`).
    Parking,
}

/// What a PBX list says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListUpdate {
    /// The members and their states. With `full` these are all members of the list, otherwise
    /// only those that changed.
    Members {
        full: bool,
        members: Vec<ListMember>,
    },
    /// The PBX has no list that tells which extensions can be reached; the lamps still follow.
    WithoutPresence,
    /// The PBX does not offer this list, or it stopped. It is asked again later.
    Unavailable,
}

/// A member of a PBX list. What is `None` did not change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListMember {
    /// The extension, without the host.
    pub number: String,
    pub name: Option<String>,
    pub presence: Option<Presence>,
    pub reach: Option<Reach>,
    /// Told together with `reach`.
    pub status: Option<UserStatus>,
}

/// Every call of the engine at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallsState {
    /// The call the user is in: the one that is talking, dialing, ringing alone, or held by hand.
    pub current: Option<u64>,
    /// `SipCommand::Conference` for the current call would join at least one more call.
    pub can_join: bool,
    /// All calls, ordered by id.
    pub calls: Vec<CallStatus>,
}

impl CallsState {
    pub fn get(&self, call_id: u64) -> Option<&CallStatus> {
        self.calls.iter().find(|call| call.call_id == call_id)
    }
}

/// What one call is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallStatus {
    pub call_id: u64,
    /// We put the call on hold.
    pub held: bool,
    /// The user silenced the microphone; stays set while the call is on hold.
    pub muted: bool,
    pub recording: bool,
    /// The call is part of the conference: everybody in it hears everybody else.
    pub conference: bool,
    /// Nobody hears this participant of the conference, who still hears the others.
    pub silenced: bool,
    /// This participant of the conference hears nobody.
    pub deafened: bool,
    /// This participant is the user: the far end is the same line of this phone that the first
    /// participant's call runs on. Silencing it mutes the microphone; it cannot be deafened.
    pub organizer: bool,
}

/// One chunk (~1 s) of a recorded call: mono 16-bit PCM of both sides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedAudio {
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

/// Where a recorded call's audio goes. Bounded and separate from the events, so a slow shell
/// neither grows the event queue nor delays a call; a chunk that finds it full is dropped.
pub type RecordingSink = tokio::sync::mpsc::Sender<RecordedAudio>;

/// Why a call ended, as seen from this phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// We hung up (or cancelled before the far end answered).
    LocalHangup,
    /// The far end hung up.
    RemoteHangup,
    /// The caller gave up before we answered (CANCEL).
    Missed,
    /// Another phone answered the call while it was ringing here too (CANCEL with a `Reason`).
    AnsweredElsewhere,
    /// The far end is busy (486/600).
    Busy,
    /// The far end declined (603/403).
    Declined,
    /// No answer, network error, media failure or any other rejection.
    Failed(String),
}

/// Why an incoming call did not ring here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// `SipCommand::SetDoNotDisturb` is on for it.
    DoNotDisturb,
    /// Another call runs and call waiting is off, or there are as many calls as there may be.
    Busy,
}

/// What happened to the current call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEvent {
    /// A call is ringing on `line_id`; answer or reject it.
    Incoming {
        line_id: LineId,
        number: String,
        name: Option<String>,
        /// The number the call was first meant for, when a PBX forwarded it (`Diversion`, RFC 5806).
        diverted_from: Option<String>,
    },
    /// The call is now with someone else: the PBX has connected it to another party (a transfer,
    /// a pickup) and asserts who that is (`P-Asserted-Identity`, RFC 3325 and RFC 5876).
    Identity {
        number: String,
        name: Option<String>,
    },
    /// Our outgoing call reached the far end and it is ringing.
    Ringing,
    /// Something the user should know about the running call (a refused transfer, for example).
    Notice(String),
    /// The call is established and audio flows.
    Answered,
    /// Right after `Answered`: the codec both sides agreed on. It stays for the whole call.
    Codec(Codec),
    /// The call's audio is encrypted with SRTP, with keys from here. Right after `Codec`, or, when
    /// a handshake makes the keys, as soon as it has made them.
    Encrypted(KeyExchange),
    /// The caller should hear (or stop hearing) a local ringback tone because the far end rings
    /// without sending any audio. The engine plays it itself when it manages the audio devices; a
    /// shell that owns the audio session plays it on this event. It always stops by the time the
    /// call is answered or ended.
    LocalRingback(bool),
    /// How the audio we receive is doing; sent about once a second while packets arrive.
    Quality(MediaQuality),
    /// Everything measured about the running call. Only while [`SipCommand::SetStatistics`] asks
    /// for it, at that interval, and once more right before the call ends.
    Statistics(Box<CallStatistics>),
    /// Progress report while the PBX carries out a transfer (`None` once REFER is accepted,
    /// `Some(code)` on provisional `sipfrag` NOTIFY responses).
    TransferProgress {
        target: TransferTarget,
        status: Option<u16>,
    },
    /// The last event of every call the engine reported or was asked to place.
    Ended(CallEnd),
}

/// Where a call is being transferred to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferTarget {
    /// A number or `user@host`.
    Number(String),
    /// Whoever another call of ours, given by its `call_id`, is with.
    Call(u64),
}

/// How the call's media is doing: the audio we receive, measured from the RTP sequence numbers
/// and arrival times (RFC 3550 appendix A), and what the far end tells us in its RTCP reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaQuality {
    pub received: u64,
    pub lost: u64,
    /// RTP packets we have sent so far.
    pub sent: u64,
    /// Interarrival jitter in microseconds.
    pub jitter_us: u64,
    /// Time for a packet to reach the far end and the answer to come back; `None` until its
    /// reports have covered one of ours (or when it sends none).
    pub round_trip_us: Option<u64>,
    /// Share of our packets the far end missed in its latest report, in tenths of a percent.
    pub far_loss_permille: Option<u16>,
    /// Cumulative number of our packets the far end reported as lost in its RTCP report.
    pub far_lost: Option<u64>,
}

/// Audio devices a call opens (`System Default…` selects the OS default).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioChoice {
    pub microphone: String,
    pub speaker: String,
    /// A headset on USB or Bluetooth is used instead of these while it is connected.
    pub prefer_headset: bool,
    /// A headset that is connected goes before the ones that already are; off, after them.
    pub switch_to_new_headset: bool,
    /// Where `SipCommand::SetSpeakerphone` takes a call; `None`, or while it is not connected, the
    /// engine finds a loudspeaker. No effect on phones, whose system has only one.
    pub loudspeaker: Option<String>,
}

/// Commands the UI shell sends to the engine. This and [`SipEvent`] are the whole contract:
/// a shell never calls engine internals, it sends a command and reacts to events.
#[derive(Debug, Clone)]
pub enum SipCommand {
    /// Registers an enabled line, or unregisters a disabled one. An invalid line is reported
    /// as a failed registration event, not as an error.
    Register { line: SipLine },
    /// Removes the line's registration (`expires=0`) and stops refreshing it.
    Unregister { line_id: LineId },
    /// Starts an outgoing call to `target` (digits, extension or `user@host`) through `line`.
    /// `call_id` comes from `SipHandle::next_call_id`; the call's events carry it.
    Call {
        call_id: u64,
        line: SipLine,
        target: String,
        audio: AudioChoice,
    },
    /// Directed call pickup (RFC 3891): places an INVITE with `Replaces` for a ringing BLF target.
    PickupBlf {
        call_id: u64,
        line: SipLine,
        target: String,
        audio: AudioChoice,
    },
    /// Answers the ringing incoming call `call_id` (holding any other active call).
    Answer { call_id: u64, audio: AudioChoice },
    /// Declines the ringing incoming call `call_id`.
    Reject { call_id: u64 },
    /// Ends call `call_id`: BYE once answered, CANCEL while ringing.
    Hangup { call_id: u64 },
    /// Joins the calls on hold with the current call `call_id` into one conference, which this
    /// phone mixes. It takes those used last, as many as `EngineConfig::max_conference_calls`
    /// allows. From then on hold, resume and mute of one of its calls are for all of them.
    Conference { call_id: u64 },
    /// Silences one participant of the conference for everybody else, or lets them be heard again.
    SetSilenced { call_id: u64, silenced: bool },
    /// Lets one participant of the conference hear nobody, or everybody again.
    SetDeafened { call_id: u64, deafened: bool },
    /// Ends call `call_id` and, when it is part of the conference, all the others in it.
    HangupConference { call_id: u64 },
    /// Silences the microphone for call `call_id`.
    SetMute { call_id: u64, muted: bool },
    /// Puts call `call_id` on hold or resumes it (resuming holds any other active call).
    SetHold { call_id: u64, held: bool },
    /// Sends a DTMF digit (RFC 4733) on call `call_id`.
    SendDtmf { call_id: u64, digit: char },
    /// Transfers call `call_id` to `target` the way the line is set up (REFER or DTMF code).
    Transfer { call_id: u64, target: String },
    /// Attended transfer (RFC 3891): sends REFER with `Replaces` pointing `call_id` at
    /// `target_call_id`.
    AttendedTransfer { call_id: u64, target_call_id: u64 },
    /// Records call `call_id` into `sink`, or stops recording it (`None`); the engine closes the
    /// sink when the recording stops or the call ends; a recorded call that leaves a conference
    /// hands the recording over to the others in it. With `beep`, a short tone is played to
    /// both sides when recording starts.
    SetRecording {
        call_id: u64,
        sink: Option<RecordingSink>,
        beep: bool,
    },
    /// Parks call `call_id` by transferring it to the line's parking extension.
    Park { call_id: u64 },
    /// Opens the audio devices for call `call_id`, replacing any open ones. The engine does
    /// this itself when it answers or dials unless `EngineConfig::manage_audio` is off; a shell
    /// that owns the audio session (CallKit on iOS) sends it when the session is active.
    StartAudio { call_id: u64, audio: AudioChoice },
    /// Closes the audio devices of call `call_id`; the call itself keeps running.
    StopAudio { call_id: u64 },
    /// Sets the silence limit of a running call and the session timer interval (0 is off) for
    /// calls that start from now on.
    SetCallTimers {
        media_timeout_secs: u32,
        session_timer_secs: u32,
    },
    /// Reports detailed statistics (`CallEvent::Statistics`) of every answered call at this
    /// interval, or stops doing so (`None`, as at the start). It may change during a call; the
    /// counters run from the start of the call either way. 100 ms to 60 s, otherwise clamped.
    SetStatistics { every: Option<Duration> },
    /// Sets the volumes and the noise suppression, also for running calls.
    SetAudioTuning(AudioTuning),
    /// Asks which devices a call with this choice uses now; `SipEvent::AudioDevices` tells it.
    FindAudioDevices { audio: AudioChoice },
    /// Routes call audio to the loudspeaker (`true`) or back to the normal device/headset (`false`);
    /// ignored when unavailable or no call audio is running. There the echo is always cancelled,
    /// whatever `AudioTuning` says.
    SetSpeakerphone { on: bool },
    /// Lets a second incoming call ring while a call is running (otherwise it is answered busy).
    SetCallWaiting { enabled: bool },
    /// Refuses these incoming calls from now on, as `DndSettings::answer` of the line says; a call that
    /// is there already stays. None at the start.
    SetDoNotDisturb(DoNotDisturb),
    /// Tells the PBX of every line that publishes its state (`SipLine::publish_state`) what the user says
    /// about themselves. `None`, as at the start: nothing.
    SetUserStatus(Option<UserStatus>),
    /// Dials a code of the PBX that changes a setting there, such as `*78`. It is no call of the user:
    /// it has no `call_id`, no sound and no place among the calls. `SipEvent::FeatureCode` tells how
    /// it went.
    DialFeatureCode { line: SipLine, code: String },
    /// Switches Do Not Disturb at the PBX of a line with `DndSettings::sync`; `SipEvent::PbxDnd` tells
    /// what the PBX makes of it. A line that is not registered tells it when it is.
    SetPbxDnd { line_id: LineId, on: bool },
    /// Answers an incoming call automatically using `audio` when no other call exists
    /// (no ringing, dialing, active or held call). `None` disables auto-answer.
    SetAutoAnswer { audio: Option<AudioChoice> },
    /// Sets the extensions (`user@host`) watched through `line`; the lamp states arrive later as
    /// `SipEvent::Blf`. An empty list stops watching on that line.
    WatchBlf { line: SipLine, targets: Vec<String> },
    /// Sets which lists of the PBX (RFC 4662) are followed through `line`; the line names them.
    /// One subscription tells all members and their states, as `SipEvent::List`.
    WatchLists { line: SipLine, lists: Vec<PbxList> },
    /// Signals that the device's active network changed (e.g. Wi-Fi ↔ cellular) or that the device
    /// has slept: retires cached TCP/TLS sockets, re-registers every enabled line and tells the far
    /// end of every running call our new address. With `EngineConfig::watch_network` the engine also
    /// notices both by itself within a few seconds; a shell that hears of them from the OS sends
    /// this to save that time, or turns the watch off.
    NetworkChanged,
}
