//! Call recording: the engine's audio goes straight to a file writer, past the event loop.

use std::collections::HashMap;

use sip_core::SipCommand;
use tokio::sync::mpsc::{self, UnboundedSender};

use super::AppCore;
use super::jobs::{Job, blocking};
use crate::recording::{RecordingFolder, RecordingPart, record_call};
use crate::state::AppAction;

/// Chunks (about a second each) that may wait for a slow disk before the engine drops some.
const RECORDING_BACKLOG: usize = 30;

/// The writer of each recorded call; dropping one lets it finish its file.
pub(super) type Recordings = HashMap<u64, UnboundedSender<RecordingPart>>;

impl AppCore {
    /// Records the call into its file. A call has one, however often it is paused.
    pub(super) fn record(&mut self, call_id: u64) {
        let recording = self.recordings.entry(call_id).or_insert_with(|| {
            let (parts, received) = mpsc::unbounded_channel();
            let folder = self.state.recording_dir.clone();
            let folder = self.jobs.recording_folder(folder);
            self.due.push(write_recording(call_id, received, folder));
            parts
        });
        let (sink, part) = mpsc::channel(RECORDING_BACKLOG);
        if recording.send(part).is_err() {
            tracing::warn!(call_id, "the recording writer is gone");
            self.recordings.remove(&call_id);
            return;
        }
        self.command(SipCommand::SetRecording {
            call_id,
            sink: Some(sink),
            beep: self.state.recording_beep,
        });
    }
}

fn write_recording(
    call_id: u64,
    parts: mpsc::UnboundedReceiver<RecordingPart>,
    folder: RecordingFolder,
) -> Job {
    blocking(
        move || record_call(call_id, parts, &folder),
        move |result| match result {
            Ok(Some(path)) => {
                tracing::info!(?path, "call recording saved");
                vec![AppAction::RecordingSaved {
                    call_id,
                    path: path.display().to_string(),
                }]
            }
            Ok(None) => Vec::new(),
            Err(err) => {
                tracing::warn!(call_id, %err, "cannot record the call");
                vec![AppAction::RecordingFailed {
                    call_id,
                    reason: err.to_string(),
                }]
            }
        },
    )
}
