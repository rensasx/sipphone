//! What SRTP tracks per stream: the rollover counter, the replay window and the RTP header fields
//! its packet index is built from.

const RTP_HEADER_LEN: usize = 12;
/// How many packets behind the newest one are still accepted once (RFC 3711 §3.3.2).
const REPLAY_WINDOW: u64 = 64;
/// How many streams of the far end keep what was seen of them. A call has one at a time; it changes
/// with a transfer or when the far end starts anew.
const MAX_STREAMS: usize = 8;
const HALF_SEQUENCE_SPACE: u16 = 0x8000;

#[derive(Debug, Clone, Default)]
pub(super) struct SendState {
    pub(super) roc: u32,
    pub(super) last_seq: Option<u16>,
}

impl SendState {
    /// The rollover counter the packet with `seq` is sent under; `None` when it is used up.
    pub(super) fn roc_for(&self, seq: u16) -> Option<u32> {
        match self.last_seq {
            Some(last) if seq < last && last - seq > HALF_SEQUENCE_SPACE => self.roc.checked_add(1),
            _ => Some(self.roc),
        }
    }
}

/// What was seen of the last few streams (SSRCs) of the far end. A stream that was replaced by
/// another keeps its replay window, or its old packets would be accepted again.
#[derive(Debug, Clone, Default)]
pub(super) struct Streams<S> {
    /// The one heard last is at the end.
    seen: Vec<(u32, S)>,
}

impl<S: Clone + Default> Streams<S> {
    /// A copy of what was seen of `ssrc`; a new stream starts with nothing.
    pub(super) fn state(&self, ssrc: u32) -> S {
        let known = self.seen.iter().find(|(of, _)| *of == ssrc);
        known.map(|(_, state)| state.clone()).unwrap_or_default()
    }

    /// Keeps `state` of `ssrc`, once a packet of it has passed authentication.
    pub(super) fn keep(&mut self, ssrc: u32, state: S) {
        self.seen.retain(|(of, _)| *of != ssrc);
        if self.seen.len() >= MAX_STREAMS {
            self.seen.remove(0);
        }
        self.seen.push((ssrc, state));
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ReceiveState {
    pub(super) roc: u32,
    highest_seq: Option<u16>,
    highest_index: u64,
    /// Bit `d` is set when packet index `highest_index - d` has been seen.
    window: u64,
}

impl ReceiveState {
    /// The rollover counter and packet index a packet with `seq` belongs to (RFC 3711 appendix A).
    pub(super) fn estimate(&self, seq: u16) -> Option<(u32, u64)> {
        let roc = match self.highest_seq {
            None => 0,
            Some(last) if last < HALF_SEQUENCE_SPACE => {
                if seq > last && seq - last > HALF_SEQUENCE_SPACE {
                    self.roc.checked_sub(1)?
                } else {
                    self.roc
                }
            }
            Some(last) => {
                if seq < last && last - HALF_SEQUENCE_SPACE > seq {
                    self.roc.checked_add(1)?
                } else {
                    self.roc
                }
            }
        };
        Some((roc, u64::from(roc) << 16 | u64::from(seq)))
    }

    pub(super) fn is_replay(&self, index: u64) -> bool {
        if self.highest_seq.is_none() || index > self.highest_index {
            return false;
        }
        let behind = self.highest_index - index;
        behind >= REPLAY_WINDOW || self.window >> behind & 1 == 1
    }

    /// Records a packet that passed authentication.
    pub(super) fn accept(&mut self, roc: u32, seq: u16, index: u64) {
        if self.highest_seq.is_none() {
            self.window = 1;
        } else if index > self.highest_index {
            let ahead = index - self.highest_index;
            self.window = if ahead >= REPLAY_WINDOW {
                1
            } else {
                self.window << ahead | 1
            };
        } else {
            self.window |= 1 << (self.highest_index - index);
            return;
        }
        self.highest_index = index;
        self.highest_seq = Some(seq);
        self.roc = roc;
    }
}

/// Length of the RTP header, with its CSRC list and extension (RFC 3550 sections 5.1 and 5.3.1).
pub(super) fn header_len(packet: &[u8]) -> Option<usize> {
    if packet.len() < RTP_HEADER_LEN || packet[0] >> 6 != 2 {
        return None;
    }
    let mut len = RTP_HEADER_LEN + usize::from(packet[0] & 0x0f) * 4;
    if packet[0] & 0x10 != 0 {
        let words = packet.get(len + 2..len + 4)?;
        len += 4 + usize::from(u16::from_be_bytes([words[0], words[1]])) * 4;
    }
    (len <= packet.len()).then_some(len)
}

pub(super) fn seq_of(packet: &[u8]) -> u16 {
    u16::from_be_bytes([packet[2], packet[3]])
}

pub(super) fn ssrc_of(packet: &[u8]) -> u32 {
    u32::from_be_bytes([packet[8], packet[9], packet[10], packet[11]])
}
