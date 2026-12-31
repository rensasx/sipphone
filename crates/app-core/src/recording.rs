//! Pure-Rust 16-bit mono PCM WAV call recorder (zero extra dependencies).

use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;

use tokio::sync::mpsc::{Receiver, UnboundedReceiver};

use crate::RecordedAudio;
use crate::private_file;
use crate::{AppError, AppResult};

const WAV_HEADER_LEN: usize = 44;

/// Label of each cue point, shown by audio editors (Audacity, Audition, DAWs) as a marker.
const RESUME_LABEL: &[u8] = b"Recording resumed";

/// One uninterrupted part of a recorded call; it ends when the recording is paused.
pub type RecordingPart = Receiver<RecordedAudio>;

/// The WAV file of one call. Every recorded part of the call lands in the same file.
struct Recording {
    file: File,
    path: PathBuf,
    sample_rate: u32,
    data_bytes: u32,
    /// Sample offsets where recording was resumed after a pause; written as WAV cue points.
    resumed_at: Vec<u32>,
}

/// Subfolder created inside the OS user folder that holds the recordings.
const RECORDINGS_SUBDIR: &str = sip_core::APP_NAME;

/// Where recordings go: the folder the user chose, or else the usual one of this OS.
#[derive(Debug, Clone, Default)]
pub struct RecordingFolder {
    /// Empty when the user chose none.
    pub chosen: String,
    /// Used only when the OS has no folder of its own for music or documents.
    pub data_dir: Option<PathBuf>,
}

impl RecordingFolder {
    /// Creates the folder if it is missing.
    pub fn prepare(&self) -> AppResult<PathBuf> {
        let dir = match self.chosen.trim() {
            "" => self.usual().ok_or(AppError::NoDataDir)?,
            chosen => PathBuf::from(chosen),
        };
        fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn usual(&self) -> Option<PathBuf> {
        os_recordings_dir().or_else(|| Some(self.data_dir.as_ref()?.join("recordings")))
    }
}

/// The OS Music folder (macOS `~/Music`, Windows `FOLDERID_Music`, Linux `XDG_MUSIC_DIR`),
/// then Documents.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn os_recordings_dir() -> Option<PathBuf> {
    let user = directories::UserDirs::new()?;
    let dir = user.audio_dir().or_else(|| user.document_dir())?;
    Some(dir.join(RECORDINGS_SUBDIR))
}

/// Mobile apps are sandboxed: recordings stay in the app's own data folder.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn os_recordings_dir() -> Option<PathBuf> {
    None
}

/// Reads a 16-bit mono PCM WAV file into `(sample_rate, samples)`.
pub fn read_wav_pcm(path: &str) -> AppResult<(u32, Vec<i16>)> {
    let bytes = fs::read(path)?;
    if bytes.len() < WAV_HEADER_LEN || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AppError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not a valid WAV file",
        )));
    }
    let sample_rate = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or([0; 4]));
    // PCM ends where the data chunk says: cue/label chunks may follow it.
    let data_len = u32::from_le_bytes(bytes[40..44].try_into().unwrap_or([0; 4])) as usize;
    let pcm = bytes
        .get(WAV_HEADER_LEN..WAV_HEADER_LEN.saturating_add(data_len))
        .unwrap_or(&bytes[WAV_HEADER_LEN..]);
    let samples = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[lo, hi]| i16::from_le_bytes([lo, hi]))
        .collect();
    Ok((sample_rate.max(8_000), samples))
}

fn write_wav_header(file: &mut File, sample_rate: u32, data_bytes: u32) -> AppResult<()> {
    let byte_rate = sample_rate.saturating_mul(2);
    let mut h = [0u8; WAV_HEADER_LEN];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&data_bytes.saturating_add(36).to_le_bytes());
    h[8..12].copy_from_slice(b"WAVE");
    h[12..16].copy_from_slice(b"fmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM format
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&sample_rate.to_le_bytes());
    h[28..32].copy_from_slice(&byte_rate.to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes()); // block align
    h[34..36].copy_from_slice(&16u16.to_le_bytes()); // bits per sample
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&h)?;
    Ok(())
}

/// Writes a call's recording until `parts` closes and returns the file, or `None` when nothing
/// was recorded. Blocks for as long as the call lasts, so it needs a thread of its own.
pub fn record_call(
    call_id: u64,
    mut parts: UnboundedReceiver<RecordingPart>,
    folder: &RecordingFolder,
) -> AppResult<Option<PathBuf>> {
    let mut recording: Option<Recording> = None;
    while let Some(mut part) = parts.blocking_recv() {
        if let Some(recording) = &mut recording {
            recording.resumed_at.push(recording.data_bytes / 2);
        }
        while let Some(audio) = part.blocking_recv() {
            let recording = match &mut recording {
                Some(recording) => recording,
                None => recording.insert(Recording::create(call_id, audio.sample_rate, folder)?),
            };
            recording.append(&at_rate(audio, recording.sample_rate))?;
        }
        // While it is paused the file already plays as it is.
        if let Some(recording) = &mut recording {
            recording.update_header()?;
        }
    }
    recording.map(Recording::finish).transpose()
}

/// The samples of `audio` at `rate`. A file keeps the rate it began with, but the recording of a
/// conference may go on with a participant whose codec has another one.
fn at_rate(audio: RecordedAudio, rate: u32) -> Vec<i16> {
    let samples = audio.samples;
    if audio.sample_rate == rate || samples.is_empty() {
        return samples;
    }
    let step = f64::from(audio.sample_rate) / f64::from(rate);
    let count = (samples.len() as f64 / step) as usize;
    let sample = |at: usize| f64::from(samples[at.min(samples.len() - 1)]);
    let between = |i: usize| {
        let at = i as f64 * step;
        let (before, share) = (at as usize, at.fract());
        (sample(before) * (1.0 - share) + sample(before + 1) * share) as i16
    };
    (0..count).map(between).collect()
}

impl Recording {
    fn create(call_id: u64, sample_rate: u32, folder: &RecordingFolder) -> AppResult<Self> {
        let dir = folder.prepare()?;
        let ts = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = dir.join(format!("call-{call_id}-{ts}.wav"));
        let mut file = private_file::create(&path)?;
        write_wav_header(&mut file, sample_rate, 0)?;
        Ok(Self {
            file,
            path,
            sample_rate,
            data_bytes: 0,
            resumed_at: Vec::new(),
        })
    }

    fn append(&mut self, samples: &[i16]) -> AppResult<()> {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(&bytes)?;
        self.data_bytes = self.data_bytes.saturating_add(bytes.len() as u32);
        Ok(())
    }

    fn update_header(&mut self) -> AppResult<()> {
        write_wav_header(&mut self.file, self.sample_rate, self.data_bytes)?;
        self.file.flush()?;
        Ok(())
    }

    fn finish(mut self) -> AppResult<PathBuf> {
        self.update_header()?;
        if !self.resumed_at.is_empty() {
            write_cue_markers(&mut self.file, self.data_bytes, &self.resumed_at)?;
        }
        self.file.flush()?;
        Ok(self.path)
    }
}

/// Appends a `cue ` chunk and a `LIST`/`adtl` chunk of `labl` entries after the PCM data,
/// one per resume point, and makes the RIFF size cover them.
fn write_cue_markers(file: &mut File, data_bytes: u32, offsets: &[u32]) -> AppResult<()> {
    let mut cue = Vec::new();
    cue.extend_from_slice(&(offsets.len() as u32).to_le_bytes());
    let mut adtl = b"adtl".to_vec();
    let mut label = RESUME_LABEL.to_vec();
    label.push(0);
    if label.len() % 2 == 1 {
        label.push(0); // RIFF chunks are word-aligned
    }
    for (id, &offset) in (1u32..).zip(offsets) {
        cue.extend_from_slice(&id.to_le_bytes());
        cue.extend_from_slice(&offset.to_le_bytes()); // play-order position
        cue.extend_from_slice(b"data");
        cue.extend_from_slice(&0u32.to_le_bytes()); // chunk start
        cue.extend_from_slice(&0u32.to_le_bytes()); // block start
        cue.extend_from_slice(&offset.to_le_bytes()); // sample offset
        adtl.extend_from_slice(b"labl");
        adtl.extend_from_slice(&(4 + RESUME_LABEL.len() as u32 + 1).to_le_bytes());
        adtl.extend_from_slice(&id.to_le_bytes());
        adtl.extend_from_slice(&label);
    }
    let mut trailer = Vec::with_capacity(cue.len() + adtl.len() + 16);
    for (tag, body) in [(b"cue ", &cue), (b"LIST", &adtl)] {
        trailer.extend_from_slice(tag);
        trailer.extend_from_slice(&(body.len() as u32).to_le_bytes());
        trailer.extend_from_slice(body);
    }
    let end = WAV_HEADER_LEN as u64 + u64::from(data_bytes);
    file.seek(SeekFrom::Start(end))?;
    file.write_all(&trailer)?;
    file.set_len(end + trailer.len() as u64)?;
    let riff = data_bytes
        .saturating_add(36)
        .saturating_add(trailer.len() as u32);
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&riff.to_le_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests;
