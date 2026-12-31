//! Starting a call's media: the audio devices plus the RTP session. It starts on the answer, or
//! earlier when the far end sends audio with a provisional response (early media, RFC 3960).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use super::CallHub;
use super::helpers::{lock, session_id};
use super::port::{MediaPort, Needs, ice_terms};
use crate::error::{SipError, SipResult};
use crate::line::Codec;
use crate::media::audio::device::AudioStreams;
use crate::media::sdp::{AudioSdp, Direction, Origin};
use crate::media::security::protection::{self, Protection};
use crate::media::security::sdes::SrtpRules;
use crate::media::security::srtp::Srtp;
use crate::media::session::{MediaSession, SessionConfig};
use crate::sip::line::params::LineParams;
use crate::{AudioChoice, CallEvent, SrtpMode};

/// A running RTP session with its audio devices.
pub(super) struct Media {
    pub session: MediaSession,
    /// Dropping it closes the audio devices.
    pub devices: std::sync::mpsc::Sender<()>,
    pub payload_type: u8,
    pub codec: Codec,
    /// The SDP the session was started from (the provisional one for early media).
    pub remote: AudioSdp,
    pub protection: Protection,
}

/// What a call's media comes from: a port not used yet, or a session already running.
pub(super) enum Leg {
    Fresh {
        port: Box<MediaPort>,
        streams: AudioStreams,
    },
    Early(Box<Media>),
}

/// What we offer for a call, and the port its audio will use.
pub(super) struct OurOffer {
    pub port: MediaPort,
    pub sdp: AudioSdp,
    /// The id of our SDP session, the same in every offer and answer of the call.
    pub origin: Origin,
}

/// The ringback tone going to the speaker; dropping it stops the tone and closes the device.
pub(super) struct Ringback {
    task: tokio::task::JoinHandle<()>,
    _devices: std::sync::mpsc::Sender<()>,
}

impl Drop for Ringback {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Media {
    /// Starts the RTP session on `port`, described by `ours`, with the far end described by `remote`.
    pub(super) fn start(
        streams: AudioStreams,
        port: MediaPort,
        (ours, remote): (&AudioSdp, &AudioSdp),
        protection: Protection,
        we_offered: bool,
    ) -> SipResult<Self> {
        let (payload_type, codec) = remote
            .chosen()
            .ok_or_else(|| SipError::Sip("the far end offered no usable codec".into()))?;
        let AudioStreams {
            mic,
            speaker,
            stop: devices,
        } = streams;
        let ice = ice_terms(ours, remote, port.local, we_offered);
        let (socket, security) = port.secure(&protection)?;
        let session = MediaSession::start(
            SessionConfig {
                socket,
                remote: SocketAddr::new(remote.addr, remote.port),
                rtcp_port: remote.rtcp_port,
                rtcp_mux: remote.rtcp_mux,
                codec,
                payload_type,
                dtmf: remote.dtmf(),
                security,
                ice,
            },
            mic,
            speaker,
        );
        session.set_sending(!remote.is_hold());
        Ok(Self {
            session,
            devices,
            payload_type,
            codec,
            remote: remote.clone(),
            protection,
        })
    }

    /// The call was answered: the session that has been running since the provisional response
    /// carries on if the final answer agrees with it.
    pub(super) fn join(self, answered: &AudioSdp, protection: &Protection) -> SipResult<Self> {
        let same_media = answered.chosen() == Some((self.payload_type, self.codec));
        let same_keys = match (&self.protection, protection) {
            (Protection::Sdes(early), Protection::Sdes(now)) => early.local.has_key_of(&now.local),
            (early, now) => early == now,
        };
        // Another far end has answered than the one that was heard ringing.
        let same_path = match (&self.remote.ice, &answered.ice) {
            (Some(early), Some(now)) => early.is_same_session(now),
            _ => true,
        };
        if !same_media || !same_keys || !same_path {
            return Err(SipError::Sip(
                "the answer differs from the early media".into(),
            ));
        }
        let moved = (answered.addr, answered.port) != (self.remote.addr, self.remote.port);
        if moved || answered.dtmf() != self.remote.dtmf() {
            self.session.set_remote(
                SocketAddr::new(answered.addr, answered.port),
                answered.dtmf(),
            );
        }
        if let (Protection::Sdes(early), Protection::Sdes(now)) = (&self.protection, protection)
            && !early.remote.has_key_of(&now.remote)
        {
            self.session.rekey_receive(Srtp::new(&now.remote));
        }
        self.session.set_sending(!answered.is_hold());
        Ok(self)
    }
}

impl CallHub {
    /// The SDP of the far end, with the addresses that this call reaches it at.
    pub(super) fn read_far_sdp(&self, body: &[u8]) -> SipResult<AudioSdp> {
        let mut sdp = AudioSdp::parse(&String::from_utf8_lossy(body))?;
        self.translate(&mut sdp);
        Ok(sdp)
    }

    /// Puts the addresses this call can send to in place of the IPv4 ones that it cannot.
    pub(super) fn translate(&self, theirs: &mut AudioSdp) {
        let to_ipv4 = *lock(&self.to_ipv4);
        theirs.move_to(|ip| to_ipv4.reach(ip));
    }

    pub(super) async fn open_port(
        &self,
        params: &LineParams,
        local_ip: IpAddr,
        needs: Needs,
    ) -> SipResult<MediaPort> {
        let seen = self.lines.public_address(params.line_id);
        let servers = (self.lines.network(), &*self.nat);
        let port = MediaPort::open(servers, params, local_ip, seen, needs).await?;
        if let Some(why) = &port.turn_refusal {
            self.tell_turn_refusal(why);
        }
        Ok(port)
    }

    /// Our offer for a call of this line: all its codecs, and its keys when it encrypts.
    pub(super) async fn our_offer(
        &self,
        params: &LineParams,
        local_ip: IpAddr,
    ) -> SipResult<OurOffer> {
        let needs = Needs {
            relay: params.ice,
            certificate: params.srtp == SrtpMode::Dtls,
        };
        let port = self.open_port(params, local_ip, needs).await?;
        let mut sdp = AudioSdp::offer(local_ip, port.local.port(), &params.codecs);
        port.describe(&mut sdp, params.ice);
        protection::offer(&mut sdp, params.srtp, port.identity.as_ref())?;
        Ok(OurOffer {
            port,
            origin: Origin::new(session_id(), sdp.addr),
            sdp,
        })
    }

    /// Attaches to the shared audio hub for `codec`, or hands out silent streams when the shell owns audio.
    pub(super) async fn open_audio(
        &self,
        codec: Codec,
        audio: &AudioChoice,
    ) -> SipResult<AudioStreams> {
        if !self.manage_audio {
            return Ok(AudioStreams::silent());
        }
        let (rate, frame) = (codec.sample_rate(), codec.samples_per_packet());
        self.audio
            .attach(rate, frame, audio, Arc::clone(&self.party))
            .await
    }

    /// Audio streams for the codec chosen in `sdp`.
    pub(super) async fn open_streams(
        &self,
        sdp: &AudioSdp,
        audio: &AudioChoice,
    ) -> SipResult<AudioStreams> {
        let (_, codec) = sdp
            .chosen()
            .ok_or_else(|| SipError::Sip("the far end offered no usable codec".into()))?;
        self.open_audio(codec, audio).await
    }

    /// Starts listening (never speaking: the microphone stays muted) when a provisional response
    /// carries audio, such as a PBX announcement or ringback. `None` when there is nothing to hear
    /// or the media cannot be set up; the answer then starts the media as usual.
    pub(super) async fn start_early_media(
        &self,
        offered: &AudioSdp,
        srtp: SrtpRules,
        provisional: &[u8],
        port: &mut Option<MediaPort>,
        audio: &AudioChoice,
    ) -> Option<Media> {
        let remote = self.read_far_sdp(provisional).ok()?;
        let (_, codec) = remote.chosen()?;
        if remote.is_off() || remote.addr.is_unspecified() {
            return None;
        }
        let protection = protection::read_answer(offered, &remote, srtp)
            .inspect_err(|err| tracing::debug!(%err, "no early media: keys cannot be agreed"))
            .ok()?;
        let streams = self
            .open_audio(codec, audio)
            .await
            .inspect_err(|err| tracing::warn!(%err, "no early media: audio devices unavailable"))
            .ok()?;
        let media =
            Media::start(streams, port.take()?, (offered, &remote), protection, true).ok()?;
        media.session.set_muted(true);
        media.session.set_sending(!matches!(
            remote.direction,
            Direction::SendOnly | Direction::Inactive
        ));
        Some(media)
    }

    /// Starts the local ringback tone and tells the shell. `None` when the speaker cannot be
    /// opened (the call still rings, silently).
    pub(super) async fn start_ringback(&self, audio: &AudioChoice) -> Option<Ringback> {
        let codec = Codec::Pcmu;
        let streams = self
            .open_audio(codec, audio)
            .await
            .inspect_err(|err| tracing::warn!(%err, "no ringback tone: audio devices unavailable"))
            .ok()?;
        let AudioStreams { speaker, stop, .. } = streams;
        let (rate, frame) = (codec.sample_rate(), codec.samples_per_packet());
        let task = tokio::spawn(async move {
            let mut clock = tokio::time::interval(std::time::Duration::from_millis(u64::from(
                crate::media::rtp::PTIME_MS,
            )));
            clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut played = 0usize;
            loop {
                clock.tick().await;
                let mut samples = vec![0i16; frame];
                crate::media::audio::tones::fill_ringback(&mut samples, played, rate);
                played += frame;
                match speaker.try_send(samples) {
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                    // A full queue means the device is behind: this frame is skipped.
                    Ok(()) | Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
                }
            }
        });
        self.emit(CallEvent::LocalRingback(true));
        Some(Ringback {
            task,
            _devices: stop,
        })
    }

    /// Stops the ringback tone, if it is playing, and tells the shell.
    pub(super) fn stop_ringback(&self, ringback: &mut Option<Ringback>) {
        if ringback.take().is_some() {
            self.emit(CallEvent::LocalRingback(false));
        }
    }
}
