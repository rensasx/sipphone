//! G.722 at 64 kbit/s: wideband, one byte for two samples at 16 kHz.

use nanoaudio_g722::{G722BitRate, G722Decoder, G722Encoder};

use super::{Decoder, Encoder};

pub fn encoder() -> Box<dyn Encoder> {
    Box::new(G722Encoder::new())
}

pub fn decoder() -> Box<dyn Decoder> {
    Box::new(G722Decoder::new(G722BitRate::Rate64000))
}

impl Encoder for G722Encoder {
    fn encode(&mut self, pcm: &[i16]) -> Vec<u8> {
        let pairs = pcm.as_chunks::<2>().0.iter();
        pairs.map(|[a, b]| self.encode_pair(*a, *b)).collect()
    }
}

impl Decoder for G722Decoder {
    fn decode(&mut self, payload: &[u8]) -> Vec<i16> {
        let bytes = payload.iter();
        bytes.flat_map(|&byte| self.decode_byte(byte)).collect()
    }
}
