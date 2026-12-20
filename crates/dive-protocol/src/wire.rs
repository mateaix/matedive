use crate::types::{AxElement, DisplayGeometry, Locale, Mode, Platform, Point, Rect};
use serde::{Deserialize, Serialize};

/// Envelope wrapping JSON wire messages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope<T> {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<f64>,
    pub data: T,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandResult {
    pub cmd_id: String,
    pub ok: bool,
    pub at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_via: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WireCommand {
    pub cmd_id: String,
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ax_only: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NackScope {
    UserInput,
    Escape,
    Permission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawEventKind {
    Cleared,
    Dismissed,
    Moved,
    Paused,
    Resumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawEventBy {
    User,
    Client,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawEvent {
    pub kind: DrawEventKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<DrawEventBy>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SafetyOutcome {
    Allow,
    Confirm,
    Block,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyEvent {
    pub cmd_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<SafetyOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmRequest {
    pub confirm_id: String,
    pub summary: String,
    pub countdown_s: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cmd_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmReply {
    pub confirm_id: String,
    pub approved: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockReport {
    pub cmd_id: String,
    pub obs: Option<f64>,
    pub net: Option<f64>,
    pub inf: Option<f64>,
    pub line: Option<f64>,
    pub disp: Option<f64>,
    pub app: Option<f64>,
    pub fb: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    Active,
    Queued,
    Done,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParticipantRole {
    User,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveState {
    pub on: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_rate: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveTranscript {
    pub role: ParticipantRole,
    pub text: String,
    pub is_final: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveActivity {
    pub who: ParticipantRole,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interrupted: Option<bool>,
}

/// Strictly-typed events sent from OS/desktop client to the Rust Harness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum ClientEvent {
    #[serde(rename = "session.create")]
    SessionCreate {
        mode: Mode,
        modes: Vec<Mode>,
        platform: Platform,
        #[serde(skip_serializing_if = "Option::is_none")]
        client: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        displays: Option<Vec<DisplayGeometry>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        target_app: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        drive_consent: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        confirmations: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        locale: Option<Locale>,
        #[serde(skip_serializing_if = "Option::is_none")]
        capabilities: Option<Vec<String>>,
    },
    #[serde(rename = "input.text.append")]
    InputTextAppend {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        spoken: Option<bool>,
    },
    #[serde(rename = "input.audio.end")]
    InputAudioEnd {},
    #[serde(rename = "computer.command.results")]
    CommandResults { results: Vec<CommandResult> },
    #[serde(rename = "computer.input.nack")]
    InputNack { scope: NackScope, cmd_ids: Vec<String>, released: Vec<String> },
    #[serde(rename = "confirm.reply")]
    ConfirmReply { confirm_id: String, approved: bool },
    #[serde(rename = "client.state")]
    ClientState {
        held: Vec<String>,
        pointer: Point,
        #[serde(skip_serializing_if = "Option::is_none")]
        frontmost_app: Option<Option<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        drive_consent: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        frames_held: Option<bool>,
    },
    #[serde(rename = "media.frame.meta")]
    MediaFrameMeta {
        seq: u64,
        width: u32,
        height: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        display: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        scale: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        changed_rect: Option<Rect>,
        #[serde(skip_serializing_if = "Option::is_none")]
        captured: Option<f64>,
    },
    #[serde(rename = "ax.elements")]
    AxElements {
        table: String,
        frame_seq: u64,
        width: u32,
        height: u32,
        elements: Vec<AxElement>,
        #[serde(skip_serializing_if = "Option::is_none")]
        truncated: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unchanged: Option<bool>,
    },
    #[serde(rename = "draw.event")]
    DrawEvent {
        kind: DrawEventKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        ids: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        by: Option<DrawEventBy>,
    },
    #[serde(rename = "live.start")]
    LiveStart {
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        speak: Option<bool>,
    },
    #[serde(rename = "live.stop")]
    LiveStop {},
}

/// Strictly-typed events sent from the Rust Harness to OS/desktop client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum BrainEvent {
    #[serde(rename = "session.created")]
    SessionCreated {
        session: String,
        brain: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        decider: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stt: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        voice_local: Option<bool>,
    },
    #[serde(rename = "computer.label.updated")]
    LabelUpdated {
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    #[serde(rename = "computer.commands")]
    Commands {
        cmds: Vec<WireCommand>,
        #[serde(skip_serializing_if = "Option::is_none")]
        turn: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        frame_seq: Option<u64>,
    },
    #[serde(rename = "computer.safety.started")]
    SafetyStarted {
        cmd_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<Point>,
        #[serde(skip_serializing_if = "Option::is_none")]
        frame_seq: Option<u64>,
    },
    #[serde(rename = "computer.safety.finished")]
    SafetyFinished {
        cmd_id: String,
        outcome: SafetyOutcome,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        withdrawn: Option<bool>,
    },
    #[serde(rename = "confirm.request")]
    ConfirmRequest {
        confirm_id: String,
        summary: String,
        countdown_s: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        cmd_id: Option<String>,
    },
    #[serde(rename = "say")]
    Say { text: String },
    #[serde(rename = "task.updated")]
    TaskUpdated {
        task_id: String,
        state: TaskState,
        title: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    #[serde(rename = "clock.report")]
    ClockReport {
        cmd_id: String,
        obs: Option<f64>,
        net: Option<f64>,
        inf: Option<f64>,
        line: Option<f64>,
        disp: Option<f64>,
        app: Option<f64>,
        fb: Option<f64>,
    },
    #[serde(rename = "error")]
    Error {
        code: String,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        speech_fallback: Option<bool>,
    },
    #[serde(rename = "live.state")]
    LiveState {
        on: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fps: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        audio_rate: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "live.transcript")]
    LiveTranscript { role: ParticipantRole, text: String, is_final: bool },
    #[serde(rename = "live.activity")]
    LiveActivity {
        who: ParticipantRole,
        active: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        interrupted: Option<bool>,
    },
    #[serde(rename = "ax.query")]
    AxQuery {
        query_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        app: Option<String>,
    },
}
