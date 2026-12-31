//! Ready-made values for tests, here and in the shells.

#![allow(clippy::expect_used, reason = "used only by tests")]

use std::time::Duration;

use sip_core::{AudioEncryption, CallStatistics, IceState, MediaPath, MediaStatistics, Transport};

/// A call that has just been answered.
pub fn sample_statistics() -> CallStatistics {
    let remote = "192.0.2.10:40000".parse().expect("an address");
    CallStatistics {
        incoming: false,
        number: String::from("103"),
        lasted: Duration::ZERO,
        far_end_software: None,
        session_refresh: None,
        transport: Transport::Udp,
        sip_server: String::from("pbx.example"),
        sip_call_id: String::from("abc@pbx.example"),
        local_media: "192.0.2.1:30000".parse().expect("an address"),
        announced_local: "192.0.2.1:30000".parse().expect("an address"),
        outside: None,
        sdp_profile: "RTP/AVP",
        dtls: None,
        media: MediaStatistics {
            path: MediaPath {
                remote,
                announced_remote: remote,
                local_rtcp_port: Some(30001),
                remote_rtcp: None,
                rtcp_mux: false,
                codec: "PCMA",
                payload_type: 8,
                dtmf_payload_type: Some(101),
                sample_rate: 8000,
                packet_ms: 20,
                encryption: AudioEncryption::Off,
                ice: IceState::Off,
            },
            sent: Default::default(),
            received: Default::default(),
            buffer: Default::default(),
            reports: Default::default(),
            audio: Default::default(),
            errors: Default::default(),
        },
    }
}
