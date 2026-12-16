//! What the backend tells the UI, as typed events. The worker threads emit
//! them through a `Sink`, so they are tested without a window.

use serde::Serialize;

use crate::history::Outcome;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AssistantStatus {
    /// Starting the bundled assistant (the brain).
    Starting,
    Ready,
    /// It stopped by itself; starting it again.
    Restarting,
    /// It could not start; `message` says why.
    Failed,
    /// Nothing running (quitting, or no model chosen yet).
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskState {
    Connecting,
    Planning,
    Acting,
    WaitingForYou,
    Stopping,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    /// Preview: what would happen; nothing was done.
    Planned,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceState {
    Idle,
    Listening,
    Transcribing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UiEvent {
    Assistant {
        status: AssistantStatus,
        message: Option<String>,
    },
    TaskStarted {
        task: u64,
        text: String,
        /// What the agent sees while this task runs: an app or "Full screen".
        sharing: String,
        mode: crate::settings::TaskMode,
    },
    TaskState {
        task: u64,
        state: TaskState,
    },
    Step {
        task: u64,
        id: String,
        text: String,
        status: StepStatus,
        detail: Option<String>,
    },
    Reply {
        task: u64,
        text: String,
    },
    Notice {
        task: Option<u64>,
        message: String,
    },
    Finished {
        task: u64,
        outcome: Outcome,
        summary: String,
    },
    /// Ask the person; the approval window shows it.
    Approval {
        id: u64,
        summary: String,
        seconds: u64,
    },
    ApprovalClosed {
        id: u64,
        approved: bool,
    },
    Voice {
        state: VoiceState,
    },
    /// Microphone level 0..1 while the talk key is held.
    VoiceLevel {
        level: f32,
    },
    /// What was heard, shown for checking before it is sent.
    Transcript {
        text: String,
    },
    VoiceError {
        message: String,
    },
}

pub trait Sink: Send + Sync + 'static {
    fn emit(&self, e: UiEvent);
}

/// Collects events, for tests.
#[derive(Default)]
pub struct Recorder(pub std::sync::Mutex<Vec<UiEvent>>);

impl Sink for Recorder {
    fn emit(&self, e: UiEvent) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(e);
    }
}

impl Recorder {
    pub fn take(&self) -> Vec<UiEvent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_serialize_for_the_ui() {
        let e = UiEvent::Step {
            task: 1,
            id: "c1".into(),
            text: "Would type “hi”".into(),
            status: StepStatus::Planned,
            detail: None,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"kind": "step", "task": 1, "id": "c1", "text": "Would type “hi”", "status": "planned", "detail": null})
        );
        let a = UiEvent::Assistant {
            status: AssistantStatus::Ready,
            message: None,
        };
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            serde_json::json!({"kind": "assistant", "status": "ready", "message": null})
        );
        let s = UiEvent::TaskState {
            task: 2,
            state: TaskState::WaitingForYou,
        };
        assert_eq!(serde_json::to_value(&s).unwrap()["state"], "waitingForYou");
    }
}
