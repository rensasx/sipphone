use super::*;

fn folder(chosen: &str) -> RecordingFolder {
    RecordingFolder {
        chosen: chosen.to_owned(),
        data_dir: None,
    }
}

#[test]
fn wav_header_matches_pcm_payload_length() {
    let dir = std::env::temp_dir().join(format!("sipphone-wav-test-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sample.wav");
    let mut file = private_file::create(&path).unwrap();
    write_wav_header(&mut file, 8_000, 0).unwrap();
    let samples = [0i16, 1000, -1000, 500];
    for s in samples {
        file.write_all(&s.to_le_bytes()).unwrap();
    }
    write_wav_header(&mut file, 8_000, (samples.len() * 2) as u32).unwrap();
    file.flush().unwrap();

    let raw = fs::read(&path).unwrap();
    assert_eq!(raw.len(), WAV_HEADER_LEN + 8);
    assert_eq!(&raw[0..4], b"RIFF");
    assert_eq!(&raw[8..12], b"WAVE");
    assert_eq!(u32::from_le_bytes(raw[40..44].try_into().unwrap()), 8);
    fs::remove_file(&path).ok();
    fs::remove_dir(&dir).ok();
}

#[test]
fn pausing_and_resuming_keeps_one_file_per_call() {
    let dir = std::env::temp_dir().join(format!("sipphone-rec-test-{}", std::process::id()));
    let custom = dir.display().to_string();

    let part = |chunks: &[&[i16]]| {
        let (tx, rx) = tokio::sync::mpsc::channel(chunks.len());
        for samples in chunks {
            let audio = RecordedAudio {
                sample_rate: 8_000,
                samples: samples.to_vec(),
            };
            tx.try_send(audio).unwrap();
        }
        rx
    };
    let (parts, received) = tokio::sync::mpsc::unbounded_channel();
    parts.send(part(&[&[1], &[2]])).unwrap();
    parts.send(part(&[&[3]])).unwrap();
    drop(parts);
    let path = record_call(7, received, &folder(&custom)).unwrap().unwrap();

    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let raw = fs::read(&path).unwrap();
    assert_eq!(u32::from_le_bytes(raw[40..44].try_into().unwrap()), 6);
    // RIFF size covers the whole file, cue chunk included.
    let riff = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    assert_eq!(riff + 8, raw.len());
    // The join is a cue point at sample 2, right after the first part.
    let cue = &raw[WAV_HEADER_LEN + 6..];
    assert_eq!(&cue[0..4], b"cue ");
    assert_eq!(u32::from_le_bytes(cue[8..12].try_into().unwrap()), 1);
    assert_eq!(u32::from_le_bytes(cue[32..36].try_into().unwrap()), 2);
    assert!(raw.windows(RESUME_LABEL.len()).any(|w| w == RESUME_LABEL));
    // Playback reads only the PCM, not the markers after it.
    let (_, samples) = read_wav_pcm(&path.display().to_string()).unwrap();
    assert_eq!(samples, vec![1, 2, 3]);
    fs::remove_file(&path).ok();
    fs::remove_dir(&dir).ok();
}

#[test]
fn empty_recording_creates_no_file() {
    let dir = std::env::temp_dir().join(format!("sipphone-empty-rec-{}", std::process::id()));
    let (parts, received) = tokio::sync::mpsc::unbounded_channel();
    drop(parts);
    let result = record_call(1, received, &folder(&dir.display().to_string())).unwrap();
    assert!(result.is_none());
    assert!(!dir.exists());
}

#[test]
fn read_wav_pcm_rejects_corrupt_or_missing_files() {
    let dir = std::env::temp_dir().join(format!("sipphone-bad-wav-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();

    let missing = dir.join("nope.wav");
    assert!(read_wav_pcm(&missing.display().to_string()).is_err());

    let short = dir.join("short.wav");
    fs::write(&short, b"RIFF").unwrap();
    assert!(read_wav_pcm(&short.display().to_string()).is_err());

    let not_wav = dir.join("bad.wav");
    let mut bytes = vec![0u8; WAV_HEADER_LEN];
    bytes[0..4].copy_from_slice(b"RIFF");
    bytes[8..12].copy_from_slice(b"AVI ");
    fs::write(&not_wav, &bytes).unwrap();
    assert!(read_wav_pcm(&not_wav.display().to_string()).is_err());

    fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn recorded_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("sipphone-mode-rec-{}", std::process::id()));
    let (parts, received) = tokio::sync::mpsc::unbounded_channel();
    let (tx, rx) = tokio::sync::mpsc::channel(1);
    tx.try_send(RecordedAudio {
        sample_rate: 8_000,
        samples: vec![10, 20],
    })
    .unwrap();
    drop(tx);
    parts.send(rx).unwrap();
    drop(parts);

    let path = record_call(2, received, &folder(&dir.display().to_string()))
        .unwrap()
        .unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    // Single part has no cue chunk.
    let raw = fs::read(&path).unwrap();
    assert_eq!(raw.len(), WAV_HEADER_LEN + 4);
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_recording_that_goes_on_at_another_rate_keeps_its_speed() {
    let audio = |sample_rate, samples: &[i16]| RecordedAudio {
        sample_rate,
        samples: samples.to_vec(),
    };
    assert_eq!(at_rate(audio(8_000, &[5, 7]), 8_000), [5, 7]);
    assert_eq!(at_rate(audio(8_000, &[0, 100]), 16_000), [0, 50, 100, 100]);
    let second = vec![9; 48_000];
    assert_eq!(at_rate(audio(48_000, &second), 8_000), vec![9; 8_000]);
}
