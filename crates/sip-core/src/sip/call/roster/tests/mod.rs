mod conference;

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::{AudioChoice, DndSpan};

const LINE: LineId = LineId::from_u128(1);

struct Phone {
    roster: Arc<Mutex<Roster>>,
    events: UnboundedReceiver<SipEvent>,
    sender: EventSender,
}

impl Phone {
    fn new() -> Self {
        let (sender, events) = unbounded_channel();
        let mut roster = Roster::new(5, 3, sender.clone());
        roster.set_call_waiting(true);
        Self {
            roster: Arc::new(Mutex::new(roster)),
            events,
            sender,
        }
    }

    fn place(&self, id: u64) -> Place {
        let mut place = Place::new(Arc::clone(&self.roster), self.sender.clone(), id);
        place.announced();
        place
    }

    /// A call we placed and the far end answered.
    fn talking(&self, id: u64) -> (Place, UnboundedReceiver<Control>) {
        let (tx, rx) = unbounded_channel();
        assert!(lock(&self.roster).claim_outgoing(id, tx));
        lock(&self.roster).established(id, None);
        (self.place(id), rx)
    }

    fn ringing(&self, id: u64) -> (Place, UnboundedReceiver<Control>) {
        let (tx, rx) = unbounded_channel();
        let caller = (LINE, "300");
        assert_eq!(lock(&self.roster).claim_incoming(id, caller, tx), Ok(()));
        (self.place(id), rx)
    }

    fn act(&self, id: u64, action: Action) {
        lock(&self.roster).apply(id, action);
    }

    fn state(&self) -> CallsState {
        lock(&self.roster).reported.clone()
    }

    fn held(&self, id: u64) -> bool {
        self.state().get(id).expect("the call is reported").held
    }

    fn wanted(&self, id: u64) -> Wanted {
        lock(&self.roster).wanted(id).expect("the call is here")
    }
}

#[test]
fn resuming_a_muted_call_keeps_it_muted() {
    let phone = Phone::new();
    let _call = phone.talking(1);
    phone.act(1, Action::Mute(true));
    phone.act(1, Action::Hold(true));
    phone.act(1, Action::Hold(false));
    assert_eq!(
        phone.wanted(1),
        Wanted {
            held: false,
            silent: true,
            conference: false,
            silenced: false,
            deafened: false,
        }
    );
    phone.act(1, Action::Mute(false));
    assert!(!phone.wanted(1).silent);
}

#[test]
fn the_call_used_last_resumes_when_the_current_one_ends() {
    let phone = Phone::new();
    let _first = phone.talking(1);
    let _second = phone.talking(2);
    let _third = phone.talking(3);
    // Back to the first, then on to the third: the first was used after the second.
    phone.act(1, Action::Hold(false));
    phone.act(3, Action::Hold(false));
    phone.act(3, Action::HangUp);
    assert_eq!(phone.state().current, Some(1));
    assert!(!phone.held(1) && phone.held(2));
}

#[test]
fn a_ringing_call_never_resumes_by_itself() {
    let phone = Phone::new();
    let _held = phone.talking(1);
    let (_current, _rx) = phone.talking(2);
    let (_waiting, mut ringing) = phone.ringing(3);
    phone.act(2, Action::HangUp);
    assert_eq!(phone.state().current, Some(1));
    phone.act(3, Action::Hold(false));
    assert_eq!(phone.state().current, Some(1), "it has to be answered");
    assert!(ringing.try_recv().is_err(), "nothing was asked of it");
}

#[test]
fn answering_holds_the_current_call_and_an_unknown_call_changes_nothing() {
    let phone = Phone::new();
    let _first = phone.talking(1);
    let before = phone.state();
    phone.act(9, Action::Answer(AudioChoice::default()));
    assert_eq!(phone.state(), before);

    let _second = phone.ringing(2);
    assert_eq!(phone.state().current, Some(1));
    phone.act(2, Action::Answer(AudioChoice::default()));
    assert_eq!(phone.state().current, Some(2));
    assert!(phone.held(1) && !phone.held(2));
}

#[test]
fn a_failed_second_call_gives_the_first_one_back() {
    let phone = Phone::new();
    let _first = phone.talking(1);
    let (tx, _rx) = unbounded_channel();
    assert!(lock(&phone.roster).claim_outgoing(2, tx));
    let second = phone.place(2);
    assert!(phone.held(1));
    second.end(CallEnd::Busy);
    assert_eq!(phone.state().current, Some(1));
    assert!(!phone.held(1));
}

#[test]
fn a_call_that_only_dials_or_rings_is_not_recorded() {
    let phone = Phone::new();
    let _call = phone.ringing(1);
    let (sink, _audio) = tokio::sync::mpsc::channel(1);
    let record = |sink| Action::Record { sink, beep: false };
    phone.act(1, record(Some(sink.clone())));
    assert!(!phone.state().get(1).expect("call").recording);
    lock(&phone.roster).established(1, None);
    phone.act(1, record(Some(sink)));
    assert!(phone.state().get(1).expect("call").recording);
}

#[test]
fn every_announced_call_ends_exactly_once_even_when_its_task_dies() {
    let mut phone = Phone::new();
    let (first, _rx) = phone.talking(1);
    let (second, _rx) = phone.talking(2);
    first.end(CallEnd::RemoteHangup);
    drop(second);
    let mut ends = Vec::new();
    while let Ok(event) = phone.events.try_recv() {
        if let SipEvent::Call {
            call_id,
            event: CallEvent::Ended(end),
        } = event
        {
            ends.push((call_id, matches!(end, CallEnd::Failed(_))));
        }
    }
    assert_eq!(ends, [(1, false), (2, true)]);
    assert_eq!(phone.state(), CallsState::default());
}

#[test]
fn the_engine_waits_for_a_call_that_is_still_saying_goodbye() {
    let phone = Phone::new();
    let (call, _rx) = phone.talking(1);
    phone.act(1, Action::HangUp);
    assert_eq!(phone.state(), CallsState::default());
    assert!(!lock(&phone.roster).is_idle());
    call.end(CallEnd::LocalHangup);
    assert!(lock(&phone.roster).is_idle());
}

#[test]
fn do_not_disturb_refuses_every_new_call_and_leaves_the_running_one() {
    let phone = Phone::new();
    let (_place, mut first) = phone.talking(1);
    let claim = |id| {
        let (tx, _rx) = unbounded_channel();
        lock(&phone.roster).claim_incoming(id, (LINE, "300"), tx)
    };
    lock(&phone.roster).set_do_not_disturb(DoNotDisturb {
        lines: vec![(LINE, DndSpan::default())],
        ..DoNotDisturb::default()
    });
    assert_eq!(claim(2), Err(Refusal::DoNotDisturb));
    assert!(first.try_recv().is_err(), "the running call is left alone");
    lock(&phone.roster).set_do_not_disturb(DoNotDisturb::default());
    assert_eq!(claim(3), Ok(()));
}

#[test]
fn auto_answer_answers_a_sole_incoming_call_with_beep() {
    let phone = Phone::new();
    let choice = AudioChoice {
        microphone: String::from("Test Mic"),
        speaker: String::from("Test Speaker"),
        prefer_headset: false,
        switch_to_new_headset: false,
        loudspeaker: None,
    };
    lock(&phone.roster).set_auto_answer(Some(choice.clone()));
    let (_place, mut rx) = phone.ringing(1);
    assert!(matches!(
        rx.try_recv(),
        Ok(Control::Answer { audio, beep: true }) if audio == choice
    ));
    assert_eq!(phone.state().current, Some(1));
}

#[test]
fn auto_answer_does_not_answer_when_another_call_exists() {
    let phone = Phone::new();
    lock(&phone.roster).set_auto_answer(Some(AudioChoice::default()));

    // Existing established call.
    let _first = phone.talking(1);
    let (_second, mut rx2) = phone.ringing(2);
    assert!(rx2.try_recv().is_err());

    // Existing dialing call.
    let phone2 = Phone::new();
    lock(&phone2.roster).set_auto_answer(Some(AudioChoice::default()));
    let (tx, _rx) = unbounded_channel();
    assert!(lock(&phone2.roster).claim_outgoing(1, tx));
    let _dialing = phone2.place(1);
    let (_incoming, mut rx_in) = phone2.ringing(2);
    assert!(rx_in.try_recv().is_err());
}

#[test]
fn auto_answer_disabled_leaves_incoming_call_ringing() {
    let phone = Phone::new();
    lock(&phone.roster).set_auto_answer(None);
    let (_place, mut rx) = phone.ringing(1);
    assert!(rx.try_recv().is_err());
}

/// Others are told of a call that we have placed or answered, not of one that only rings here.
#[test]
fn what_others_may_know_follows_the_calls_and_do_not_disturb() {
    let phone = Phone::new();
    let other = LineId::from_u128(2);
    let mut activity = lock(&phone.roster).activity();
    let mut now = || activity.borrow_and_update().of(LINE);
    assert_eq!(now(), LineActivity::default());
    let ends = Ends {
        line_id: LINE,
        own: "1001".to_owned(),
        far: "200".to_owned(),
        server: "pbx".to_owned(),
        outgoing: false,
    };
    let (place, _control) = phone.ringing(1);
    lock(&phone.roster).set_ends(1, ends);
    assert!(!now().is_in_call, "it rings");
    phone.act(1, Action::Answer(AudioChoice::default()));
    assert!(now().is_in_call);
    assert!(!lock(&phone.roster).activity().borrow().of(other).is_in_call);
    drop(place);
    assert!(!now().is_in_call);

    let status = UserStatus::default();
    lock(&phone.roster).set_user_status(Some(status.clone()));
    lock(&phone.roster).set_do_not_disturb(DoNotDisturb {
        lines: vec![(LINE, DndSpan::default())],
        ..DoNotDisturb::default()
    });
    assert!(now().is_in_dnd && now().status == Some(status));
}
