//! G.711: one byte a sample at 8 kHz, by the law of America and Japan or by that of the others.

use audio_codec_algorithms::{decode_alaw, decode_ulaw, encode_alaw, encode_ulaw};

use super::{Decoder, Encoder};

#[derive(Clone, Copy)]
pub enum Law {
    /// PCMU
    Mu,
    /// PCMA
    A,
}

pub fn encoder(law: Law) -> Box<dyn Encoder> {
    Box::new(law)
}

pub fn decoder(law: Law) -> Box<dyn Decoder> {
    Box::new(law)
}

impl Encoder for Law {
    fn encode(&mut self, pcm: &[i16]) -> Vec<u8> {
        let encode = match self {
            Law::Mu => encode_ulaw,
            Law::A => encode_alaw,
        };
        pcm.iter().map(|&sample| encode(sample)).collect()
    }
}

impl Decoder for Law {
    fn decode(&mut self, payload: &[u8]) -> Vec<i16> {
        let decode = match self {
            Law::Mu => decode_ulaw,
            Law::A => decode_alaw,
        };
        payload.iter().map(|&byte| decode(byte)).collect()
    }
}
