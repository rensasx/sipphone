//! How the line's calls are carried: transport, encryption, digits, transfers, codecs and NAT.

use iced::Element;

use super::super::line_codecs;
use super::super::rows::{self, Choice, Label};
use super::dnd;
use crate::screen::{LineEditorModal, ScreenAction, SecretText};
use crate::ui::i18n::Strings;
use crate::ui::theme::Palette;
use app_core::{
    DEFAULT_REGISTER_EXPIRES_SECS, DtlsCertificate, DtmfMode, SipLine, SrtpMode, TransferMethod,
    Transport, TurnTransport,
};

pub(super) fn transport_choices<'a>(
    draft: &SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let choices = Transport::ALL.map(|t| {
        let tip = match t {
            Transport::Auto => s.signaling.tip_auto,
            Transport::Tls => s.signaling.tip_tls,
            Transport::Udp => s.signaling.tip_udp,
            Transport::Tcp => s.signaling.tip_tcp,
            Transport::Wss => s.signaling.tip_wss,
        };
        Choice::tip(t, t.label(), tip)
    });
    rows::segments(p, draft.transport, choices, |t| {
        Some(ScreenAction::SetDraftTransport(t))
    })
}

fn srtp_choices<'a>(draft: &SipLine, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let choices = SrtpMode::ALL.map(|mode| {
        let tip = match mode {
            SrtpMode::Disabled => s.signaling.srtp_off,
            SrtpMode::Optional => s.signaling.srtp_optional,
            SrtpMode::Mandatory => s.signaling.srtp_mandatory,
            SrtpMode::Dtls => s.signaling.srtp_dtls,
        };
        Choice::tip(mode, mode.label(), tip)
    });
    rows::segments(p, draft.srtp, choices, |mode| {
        Some(ScreenAction::SetDraftSrtp(mode))
    })
}

/// Only a DTLS line has this choice (`SipLine::dtls_certificate`).
fn certificate_row<'a>(
    draft: &SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let is_dtls = draft.srtp == SrtpMode::Dtls;
    let choices = DtlsCertificate::ALL.map(|kind| {
        let tip = match kind {
            DtlsCertificate::Ecdsa => s.tip_dtls_ecdsa,
            DtlsCertificate::Rsa => s.tip_dtls_rsa,
        };
        Choice::tip(kind, kind.label(), tip)
    });
    let label = Label::new(p, s.field_dtls_certificate).note(p, s.desc_dtls_certificate);
    let label = if is_dtls {
        label
    } else {
        label.color(p.text_muted)
    };
    let choices = rows::segments(p, draft.dtls_certificate, choices, move |kind| {
        is_dtls.then_some(ScreenAction::SetDraftDtlsCertificate(kind))
    });
    rows::row_of(label, choices)
}

fn dtmf_choices<'a>(draft: &SipLine, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let choices = DtmfMode::ALL.map(|mode| {
        let tip = match mode {
            DtmfMode::Auto => s.tip_dtmf_auto,
            DtmfMode::Rfc4733 => s.tip_dtmf_events,
            DtmfMode::SipInfo => s.tip_dtmf_info,
            DtmfMode::Inband => s.tip_dtmf_inband,
        };
        Choice::tip(mode, mode.label(), tip)
    });
    rows::segments(p, draft.dtmf, choices, |mode| {
        Some(ScreenAction::SetDraftDtmf(mode))
    })
}

fn transfer_choices<'a>(
    draft: &SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let choices = TransferMethod::ALL.map(|method| {
        let tip = match method {
            TransferMethod::Refer => s.tip_transfer_refer,
            TransferMethod::Dtmf => s.tip_transfer_dtmf,
        };
        Choice::tip(method, method.label(), tip)
    });
    rows::segments(p, draft.transfer, choices, |method| {
        Some(ScreenAction::SetDraftTransfer(method))
    })
}

pub(super) fn transport<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let draft = &modal.draft;
    let ws_path = if draft.transport == Transport::Wss {
        let changed = ScreenAction::UpdateDraftWsPath;
        rows::field(p, s.field_ws_path, &draft.ws_path, changed)
    } else {
        rows::disabled_field(p, s.field_ws_path, &draft.ws_path)
    };
    let choice = |name, note, choices| rows::row_of(Label::new(p, name).note(p, note), choices);
    vec![
        rows::card(
            p,
            vec![
                choice(
                    s.field_transport,
                    s.desc_transport,
                    transport_choices(draft, p, s),
                ),
                ws_path,
                choice(s.field_srtp, s.desc_srtp, srtp_choices(draft, p, s)),
                certificate_row(draft, p, s),
                choice(s.field_dtmf, s.desc_dtmf, dtmf_choices(draft, p, s)),
                rows::number_field(
                    p,
                    s.field_expires,
                    &modal.register_expires,
                    DEFAULT_REGISTER_EXPIRES_SECS,
                    ScreenAction::UpdateDraftExpires,
                ),
            ],
        ),
        dnd::group(draft, p, s),
        pbx_features(draft, p, s),
        push_proxy(draft, p, s),
    ]
}

fn pbx_features<'a>(
    draft: &'a SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let transfer_code = if draft.transfer == TransferMethod::Dtmf {
        let changed = ScreenAction::UpdateDraftTransferDtmf;
        rows::field(p, s.field_transfer_dtmf, &draft.transfer_dtmf, changed)
    } else {
        rows::disabled_field(p, s.field_transfer_dtmf, &draft.transfer_dtmf)
    };
    rows::group(
        p,
        s.section_pbx,
        vec![
            rows::row_of(
                Label::new(p, s.field_transfer).note(p, s.desc_transfer),
                transfer_choices(draft, p, s),
            ),
            transfer_code,
            rows::field(
                p,
                s.field_park_target,
                &draft.park_target,
                ScreenAction::UpdateDraftParkTarget,
            ),
            rows::field(
                p,
                s.field_pickup_prefix,
                &draft.pickup_prefix,
                ScreenAction::UpdateDraftPickupPrefix,
            ),
            rows::field(
                p,
                s.field_extension_list,
                &draft.extension_list,
                ScreenAction::UpdateDraftExtensionList,
            ),
            rows::field(
                p,
                s.field_parking_list,
                &draft.parking_list,
                ScreenAction::UpdateDraftParkingList,
            ),
            rows::switch(
                p,
                Label::new(p, s.status.publish).note(p, s.status.desc_publish),
                draft.publish_state,
                ScreenAction::ToggleDraftPublishState,
            ),
        ],
    )
}

fn push_proxy<'a>(
    draft: &'a SipLine,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    rows::group(
        p,
        s.section_push_proxy,
        vec![
            missing_feature(p, s, s.toggle_push_enabled),
            rows::disabled_field(p, s.field_push_proxy, &draft.push_proxy_url),
            rows::disabled_field(p, s.field_push_param, &draft.push_param),
        ],
    )
}

/// Not implemented in the engine yet: shown disabled, never as a working switch.
fn missing_feature<'a>(
    p: Palette,
    s: &'static Strings,
    name: &'static str,
) -> Element<'a, ScreenAction> {
    let label = Label::new(p, name).note(p, s.not_available_yet);
    rows::switch(p, label, false, None)
}

pub(super) fn codecs_and_nat<'a>(
    draft: &'a SipLine,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let ice = rows::switch(
        p,
        Label::new(p, s.toggle_ice).note(p, s.desc_ice),
        draft.ice_enabled,
        Some(ScreenAction::ToggleDraftIce),
    );
    let stun = rows::switch(
        p,
        Label::new(p, s.toggle_stun).note(p, s.desc_stun),
        draft.stun_enabled,
        Some(ScreenAction::ToggleDraftStun),
    );
    let stun_server = rows::field_if(
        draft.stun_enabled,
        p,
        (s.field_stun_server, &draft.stun_server),
        ScreenAction::UpdateDraftStunServer,
    );
    let mut nat = vec![ice, stun, stun_server];
    nat.extend(turn_rows(draft, p, s));
    vec![
        line_codecs::view(&draft.codecs, p, s),
        rows::group(p, s.section_nat, nat),
    ]
}

/// `counts`: without a TURN server the row stays, but nothing in it can be chosen.
fn turn_transport_row<'a>(
    draft: &SipLine,
    counts: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let choices = TurnTransport::ALL.map(|transport| {
        let tip = match transport {
            TurnTransport::Auto => s.turn.tip_auto,
            TurnTransport::Udp => s.turn.tip_udp,
            TurnTransport::Tcp => s.turn.tip_tcp,
            TurnTransport::Tls => s.turn.tip_tls,
        };
        Choice::tip(transport, transport.label(), tip)
    });
    let label = Label::new(p, s.turn.transport).note(p, s.turn.desc_transport);
    let label = if counts {
        label
    } else {
        label.color(p.text_muted)
    };
    let choices = rows::segments(p, draft.turn.transport, choices, move |transport| {
        counts.then_some(ScreenAction::SetDraftTurnTransport(transport))
    });
    rows::row_of(label, choices)
}

/// Only ICE tells the far end of an address on a TURN server, so without it all of this is off.
fn turn_rows<'a>(
    draft: &'a SipLine,
    p: Palette,
    s: &'static Strings,
) -> [Element<'a, ScreenAction>; 5] {
    let turn = &draft.turn;
    let counts = draft.ice_enabled && turn.enabled;
    let password = |typed| ScreenAction::UpdateDraftTurnPassword(SecretText(typed));
    let password: Option<fn(String) -> ScreenAction> = if counts { Some(password) } else { None };
    [
        rows::switch(
            p,
            Label::new(p, s.turn.enabled).note(p, s.turn.desc_enabled),
            turn.enabled,
            draft.ice_enabled.then_some(ScreenAction::ToggleDraftTurn),
        ),
        rows::field_if(
            counts,
            p,
            (s.turn.server, &turn.server),
            ScreenAction::UpdateDraftTurnServer,
        ),
        turn_transport_row(draft, counts, p, s),
        rows::field_if(
            counts,
            p,
            (s.turn.username, &turn.username),
            ScreenAction::UpdateDraftTurnUsername,
        ),
        rows::secret_field(p, s.turn.password, &turn.password, password),
    ]
}
