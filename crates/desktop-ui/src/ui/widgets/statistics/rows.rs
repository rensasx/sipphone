//! What the statistics window says: every measurement as a named row, by section.

use std::fmt::Display;
use std::net::SocketAddr;
use std::time::Duration;

use iced::widget::{button, column, container, row, text};
use iced::{Border, Color, Element, Length};

use crate::screen::ScreenAction;
use crate::ui::i18n::StatisticsStrings;
use crate::ui::theme::{self, Palette};
use app_core::{
    AudioEncryption, CallStatistics, IceState, KeyExchange, MediaStatistics, OutsideAddress,
    QualityLevel, format_duration, quality_level,
};

const LABEL_WIDTH: f32 = 168.0;
const BOX_RADIUS: f32 = 6.0;
/// Loudest value of a 16-bit sample: 0 dBFS.
const FULL_SCALE: f64 = 32_768.0;
pub(super) const UNKNOWN: &str = "—";

/// One measurement: its name, its value and, when it says good or bad, how good.
pub(super) struct Line {
    pub label: &'static str,
    pub value: String,
    pub level: Option<QualityLevel>,
    /// Too long for its column: it stands in a box of its own, under its name.
    boxed: bool,
    /// Stands in the box, beside the name.
    copy: Option<CopyButton>,
}

/// Puts the value on the clipboard.
pub(super) struct CopyButton {
    pub name: &'static str,
    pub color: Color,
    pub action: ScreenAction,
}

impl Line {
    fn rated(label: &'static str, value: impl Display, level: Option<QualityLevel>) -> Self {
        Self {
            label,
            value: value.to_string(),
            level,
            boxed: false,
            copy: None,
        }
    }

    fn boxed(self) -> Self {
        Self {
            boxed: true,
            ..self
        }
    }

    fn with_copy(self, copy: Option<CopyButton>) -> Self {
        Self {
            copy,
            ..self.boxed()
        }
    }

    pub fn view<'a>(self, p: Palette) -> Element<'a, ScreenAction> {
        let color = self
            .level
            .map_or(p.text_primary, |level| theme::quality_color(p, level));
        let label = text(self.label)
            .size(12)
            .color(p.text_secondary)
            .wrapping(text::Wrapping::Word);
        // Addresses and ids have no spaces to break at.
        let value = text(self.value)
            .size(12)
            .color(color)
            .width(Length::Fill)
            .wrapping(text::Wrapping::WordOrGlyph);
        if !self.boxed {
            return row![label.width(LABEL_WIDTH), value].spacing(8).into();
        }
        let mut head = row![label.width(Length::Fill)].spacing(8);
        if let Some(copy) = self.copy {
            let name = text(copy.name).size(12).color(copy.color);
            let style = theme::subtle_icon_button_style(p, copy.color);
            head = head.push(
                button(name)
                    .padding([0, 6])
                    .style(style)
                    .on_press(copy.action),
            );
        }
        container(column![head, value].spacing(1))
            .width(Length::Fill)
            .padding([4, 8])
            .style(move |_| container::Style {
                background: Some(p.track_bg.into()),
                border: Border {
                    color: p.border_strong,
                    width: 1.0,
                    radius: BOX_RADIUS.into(),
                },
                ..Default::default()
            })
            .into()
    }
}

pub(super) fn sections(
    statistics: &CallStatistics,
    copy: Option<CopyButton>,
    s: &StatisticsStrings,
) -> Vec<(&'static str, Vec<Line>)> {
    let media = &statistics.media;
    vec![
        (s.section_call, call_lines(statistics, copy, s)),
        (s.section_connection, connection_lines(statistics, s)),
        (s.section_encryption, encryption_lines(statistics, s)),
        (s.section_sent, sent_lines(media, s)),
        (s.section_received, received_lines(media, s)),
        (s.section_buffer, buffer_lines(media, s)),
        (s.section_reports, report_lines(media, s)),
        (s.section_audio, audio_lines(media, s)),
        (s.section_errors, error_lines(media, s)),
    ]
}

fn call_lines(
    statistics: &CallStatistics,
    copy: Option<CopyButton>,
    s: &StatisticsStrings,
) -> Vec<Line> {
    let known_text = |text: &str| known(Some(text).filter(|text| !text.is_empty()));
    let session_timer = statistics.session_refresh.map_or_else(
        || s.none.to_owned(),
        |timer| {
            let by = if timer.by_us {
                s.refreshed_by_us
            } else {
                s.refreshed_by_them
            };
            format!("{} s, {by}", timer.expires.as_secs())
        },
    );
    vec![
        plain(s.number, known_text(&statistics.number)),
        plain(
            s.direction,
            if statistics.incoming {
                s.incoming
            } else {
                s.outgoing
            },
        ),
        plain(s.lasted, format_duration(statistics.lasted.as_secs())),
        plain(s.transport, statistics.transport.label()),
        plain(s.server, &statistics.sip_server),
        plain(
            s.far_end_software,
            known(statistics.far_end_software.as_deref()),
        ),
        plain(s.session_timer, session_timer),
        plain(s.call_id, &statistics.sip_call_id).with_copy(copy),
    ]
}

/// What protects the audio, as it is in use, and where its keys come from.
fn encryption_lines(statistics: &CallStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let encryption = statistics.media.path.encryption;
    // Whoever can read the SIP messages can take the keys out of them.
    let keys_are_open = !statistics.transport.is_encrypted();
    let (method, keys, cipher) = match encryption {
        AudioEncryption::Off => (s.none, plain(s.keys, UNKNOWN), UNKNOWN),
        AudioEncryption::AwaitingKeys => (
            KeyExchange::Dtls.label(),
            Line::rated(s.keys, s.awaiting_keys, Some(QualityLevel::Fair)),
            UNKNOWN,
        ),
        AudioEncryption::On { keys, suite } => {
            let origin = match keys {
                KeyExchange::Sdes if keys_are_open => {
                    Line::rated(s.keys, s.keys_sdes_open, Some(QualityLevel::Fair))
                }
                KeyExchange::Sdes => plain(s.keys, s.keys_sdes),
                KeyExchange::Dtls => plain(s.keys, s.keys_dtls),
            };
            (keys.label(), origin, suite)
        }
    };
    let dtls = statistics.dtls.as_ref();
    let opened_by = dtls.map(|dtls| {
        if dtls.we_open {
            s.opened_by_us
        } else {
            s.opened_by_them
        }
    });
    vec![
        Line::rated(s.method, method, Some(encryption_level(encryption))),
        plain(s.cipher, cipher),
        keys,
        plain(s.sdp_profile, statistics.sdp_profile),
        plain(s.handshake, known(opened_by)),
        certificate(s.our_certificate, dtls.map(|dtls| &dtls.our_fingerprint)),
        certificate(
            s.their_certificate,
            dtls.map(|dtls| &dtls.their_fingerprint),
        ),
    ]
}

/// A fingerprint on two lines of the same length, so that it can be compared by eye.
fn certificate(label: &'static str, fingerprint: Option<&String>) -> Line {
    let Some(fingerprint) = fingerprint else {
        return plain(label, UNKNOWN).boxed();
    };
    let half = fingerprint.len().div_ceil(2);
    let value = match fingerprint.split_at_checked(half) {
        Some((first, second)) => format!("{first}\n{second}"),
        None => fingerprint.clone(),
    };
    plain(label, value).boxed()
}

fn ip_version(address: SocketAddr) -> &'static str {
    if address.ip().to_canonical().is_ipv4() {
        "IPv4"
    } else {
        "IPv6"
    }
}

/// The address and who has told it.
fn outside(seen: OutsideAddress) -> String {
    let address = match seen.port {
        Some(port) => SocketAddr::new(seen.ip, port).to_string(),
        None => seen.ip.to_string(),
    };
    format!("{address} ({})", seen.seen_by.label())
}

fn ice(state: &IceState, s: &StatisticsStrings) -> String {
    match state {
        IceState::Off => s.none.to_owned(),
        IceState::Checking => s.ice_checking.to_owned(),
        IceState::Connected { ours: None } => s.ice_connected.to_owned(),
        IceState::Connected { ours: Some(ours) } => {
            format!("{} ({})", s.ice_connected, ours.kind)
        }
    }
}

fn connection_lines(statistics: &CallStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let path = &statistics.media.path;
    let rtcp = |own: Option<String>| {
        if path.rtcp_mux {
            s.rtcp_shared.to_owned()
        } else {
            known(own)
        }
    };
    vec![
        plain(s.ip_version, ip_version(path.remote)),
        plain(s.local_audio, statistics.local_media),
        plain(
            s.outside,
            statistics.outside.map_or(UNKNOWN.to_owned(), outside),
        ),
        plain(s.announced_local, statistics.announced_local),
        plain(s.remote_audio, path.remote),
        plain(s.announced_audio, path.announced_remote),
        plain(
            s.local_rtcp,
            rtcp(path.local_rtcp_port.map(|port| port.to_string())),
        ),
        plain(
            s.remote_rtcp,
            rtcp(path.remote_rtcp.map(|addr| addr.to_string())),
        ),
        plain(s.codec, path.codec),
        plain(s.payload_type, path.payload_type),
        plain(
            s.dtmf_payload_type,
            path.dtmf_payload_type
                .map_or_else(|| s.none.to_owned(), |pt| pt.to_string()),
        ),
        plain(s.sample_rate, format!("{} Hz", path.sample_rate)),
        plain(s.packet_time, format!("{} ms", path.packet_ms)),
        plain(s.ice, ice(&path.ice, s)),
    ]
}

fn sent_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let sent = &media.sent;
    vec![
        plain(s.packets, sent.packets),
        plain(s.bytes, sent.bytes),
        plain(s.bitrate, kilobits(sent.recent_bits_per_sec)),
        plain(s.ssrc, ssrc(sent.ssrc)),
    ]
}

fn received_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let received = &media.received;
    vec![
        plain(s.packets, received.packets),
        plain(s.bytes, received.bytes),
        plain(s.bitrate, kilobits(received.recent_bits_per_sec)),
        plain(s.ssrc, received.ssrc.map_or(UNKNOWN.to_owned(), ssrc)),
        Line::rated(
            s.lost,
            format!("{} ({})", received.lost, percent(received.lost_permille)),
            Some(loss_level(received.lost_permille)),
        ),
        Line::rated(
            s.recent_loss,
            percent(received.recent_lost_permille),
            Some(loss_level(received.recent_lost_permille)),
        ),
        plain(s.out_of_order, received.out_of_order),
        plain(s.stream_changes, received.stream_changes),
        Line::rated(
            s.jitter,
            millis(received.jitter),
            Some(jitter_level(received.jitter)),
        ),
        plain(s.max_jitter, millis(received.max_jitter)),
        plain(s.last_packet, ago(received.silent_for)),
        plain(s.longest_silence, millis(received.longest_silence)),
    ]
}

fn report_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let reports = &media.reports;
    let round_trip_range = match (reports.min_round_trip, reports.max_round_trip) {
        (Some(min), Some(max)) => format!("{} / {}", millis(min), millis(max)),
        _ => UNKNOWN.to_owned(),
    };

    vec![
        plain(s.reports_sent, reports.sent),
        plain(s.reports_received, reports.received),
        plain(s.last_report, ago(reports.last_received)),
        Line::rated(
            s.round_trip,
            reports.round_trip.map_or(UNKNOWN.to_owned(), millis),
            reports
                .round_trip
                .map(|trip| quality_level(0.0, 0.0, Some(as_millis(trip)))),
        ),
        plain(s.round_trip_range, round_trip_range),
        Line::rated(
            s.far_loss,
            reports
                .far_lost_permille
                .map_or(UNKNOWN.to_owned(), percent),
            reports.far_lost_permille.map(loss_level),
        ),
        plain(s.far_lost, known(reports.far_lost)),
        Line::rated(
            s.far_jitter,
            reports.far_jitter.map_or(UNKNOWN.to_owned(), millis),
            reports.far_jitter.map(jitter_level),
        ),
    ]
}

fn buffer_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let buffer = &media.buffer;
    vec![
        plain(s.buffered, millis(buffer.buffered)),
        plain(s.target, millis(buffer.target)),
        plain(s.concealed, buffer.concealed),
        plain(s.late, buffer.late),
        plain(s.duplicates, buffer.duplicates),
        plain(s.overflowed, buffer.overflowed),
        plain(s.restarts, buffer.restarts),
    ]
}

fn audio_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let audio = &media.audio;
    vec![
        plain(s.sent_peak, decibels(audio.sent_peak, s)),
        plain(s.played_peak, decibels(audio.played_peak, s)),
        plain(s.microphone_gaps, audio.microphone_gaps),
        plain(s.speaker_drops, audio.speaker_drops),
    ]
}

fn error_lines(media: &MediaStatistics, s: &StatisticsStrings) -> Vec<Line> {
    let errors = &media.errors;
    vec![
        fault(s.send_failed, errors.send_failed),
        fault(s.receive_failed, errors.receive_failed),
        fault(s.foreign_source, errors.foreign_source),
        fault(s.decrypt_failed, errors.decrypt_failed),
        fault(s.malformed, errors.malformed),
        fault(s.unknown_payload, errors.unknown_payload),
        plain(
            s.last_network_error,
            errors.last_network_error.as_deref().unwrap_or(UNKNOWN),
        ),
    ]
}

fn plain(label: &'static str, value: impl Display) -> Line {
    Line::rated(label, value, None)
}

/// A counter that should stay at zero.
fn fault(label: &'static str, count: u64) -> Line {
    let level = (count > 0).then_some(QualityLevel::Poor);
    Line::rated(label, count, level)
}

fn known(value: Option<impl Display>) -> String {
    value.map_or_else(|| UNKNOWN.to_owned(), |value| value.to_string())
}

fn as_millis(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

fn millis(time: Duration) -> String {
    format!("{:.1} ms", as_millis(time))
}

fn ago(since: Option<Duration>) -> String {
    since.map_or_else(
        || UNKNOWN.to_owned(),
        |since| format!("{:.1} s", since.as_secs_f64()),
    )
}

fn percent(permille: u16) -> String {
    format!("{:.1}%", f64::from(permille) / 10.0)
}

fn kilobits(bits_per_sec: u64) -> String {
    format!("{:.1} kbit/s", bits_per_sec as f64 / 1000.0)
}

fn ssrc(id: u32) -> String {
    format!("0x{id:08X}")
}

fn decibels(peak: u16, s: &StatisticsStrings) -> String {
    if peak == 0 {
        return s.silence.to_owned();
    }
    format!("{:.0} dBFS", 20.0 * (f64::from(peak) / FULL_SCALE).log10())
}

/// Plain audio is not a fault, but it should catch the eye.
pub(super) fn encryption_level(encryption: AudioEncryption) -> QualityLevel {
    match encryption {
        AudioEncryption::On { .. } => QualityLevel::Good,
        AudioEncryption::Off | AudioEncryption::AwaitingKeys => QualityLevel::Fair,
    }
}

fn loss_level(permille: u16) -> QualityLevel {
    quality_level(f64::from(permille) / 10.0, 0.0, None)
}

fn jitter_level(jitter: Duration) -> QualityLevel {
    quality_level(0.0, as_millis(jitter), None)
}
