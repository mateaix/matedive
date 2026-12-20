//! Canonical wire protocol, binary media framing, typed command AST,
//! key-combo normalization, URL validation, and coordinate mapping for MateDive.

pub mod command;
pub mod keys;
pub mod links;
pub mod mapping;
pub mod media;
pub mod types;
pub mod wire;

pub use command::{Command, DrawCommand, DrawShape, LineError, LineParser, TaskOp, parse_line};
pub use keys::{KeyCombo, normalize_key, parse_combo};
pub use links::{resolve_app_alias, validate_open_target};
pub use mapping::Mapping;
pub use media::{MEDIA_HEADER_LEN, MediaError, MediaFrame, MediaKind};
pub use types::{
    AxElement, AxLayer, CoordinateSpace, DisplayGeometry, Locale, Mode, MouseButton, ObservedVia,
    Platform, Point, Rect,
};
pub use wire::{
    BrainEvent, ClientEvent, ClockReport, CommandResult, ConfirmReply, ConfirmRequest, DrawEvent,
    DrawEventKind, Envelope, LiveActivity, LiveState, LiveTranscript, SafetyEvent, SafetyOutcome,
    WireCommand,
};
