use crate::keys::{KeyCombo, parse_combo};
use crate::links::validate_open_target;
use crate::types::{AxElement, CoordinateSpace, MouseButton, Platform, Point, Rect};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskOp {
    Delegate,
    Add,
    Status,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DrawShape {
    Box,
    Highlight,
    Circle,
    Ellipse,
    Line,
    Arrow,
    Step,
    Label,
    Card,
    Answer,
    Text,
    Clear,
    Erase,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawCommand {
    pub shape: DrawShape,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_rect: Option<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub keep: bool,
}

/// Strongly-typed command AST shared across parser, safety gate, wire, and executor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Move { x: f64, y: f64 },
    Click { x: f64, y: f64, button: MouseButton, count: u8 },
    DoubleClick { x: f64, y: f64 },
    Drag { x1: f64, y1: f64, x2: f64, y2: f64 },
    Scroll { x: f64, y: f64, dx: f64, dy: f64 },
    Type { text: String },
    Press { combo: KeyCombo },
    Hold { target: HoldTarget },
    Release { target: ReleaseTarget },
    Wait { ms: u64 },
    Open { target: String },
    Copy { rect: Rect },
    ElementPress { n: u32 },
    ElementType { n: u32, text: String },
    ElementFocus { n: u32 },
    Inspect { rect: Rect },
    Say { text: String },
    Done { summary: String },
    Note { text: String },
    Task { op: TaskOp, text: String },
    Point { x: f64, y: f64, element: Option<u32> },
    Draw(DrawCommand),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoldTarget {
    Mouse,
    Key(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReleaseTarget {
    Mouse,
    Key(String),
    All,
}

impl Command {
    /// True if this command mutates OS input state or launches an external target.
    pub fn is_mutating(&self) -> bool {
        !matches!(
            self,
            Command::Wait { .. }
                | Command::Inspect { .. }
                | Command::Say { .. }
                | Command::Done { .. }
                | Command::Note { .. }
                | Command::Task { .. }
                | Command::Point { .. }
                | Command::Draw(_)
        )
    }

    pub fn is_guide_allowed(&self) -> bool {
        !self.is_mutating()
    }

    pub fn target_point(&self) -> Option<Point> {
        match self {
            Command::Move { x, y }
            | Command::Click { x, y, .. }
            | Command::DoubleClick { x, y }
            | Command::Scroll { x, y, .. }
            | Command::Point { x, y, .. } => Some(Point::new(*x, *y)),
            Command::Drag { x2, y2, .. } => Some(Point::new(*x2, *y2)),
            Command::Copy { rect } | Command::Inspect { rect } => Some(rect.center()),
            _ => None,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LineError {
    #[error("empty line")]
    Empty,
    #[error("unknown command verb: {0}")]
    UnknownVerb(String),
    #[error("invalid arguments for `{verb}`: {reason}")]
    InvalidArgs { verb: String, reason: String },
    #[error("unterminated quoted string")]
    UnterminatedQuote,
    #[error("coordinate out of bounds: ({x}, {y}) for frame {w}x{h}")]
    OutOfBounds { x: i64, y: i64, w: u32, h: u32 },
    #[error("unknown element #{0}")]
    UnknownElement(u32),
    #[error("element #{0} is disabled")]
    DisabledElement(u32),
}

#[derive(Debug, Clone)]
pub struct ParseContext<'a> {
    pub frame_width: u32,
    pub frame_height: u32,
    pub space: CoordinateSpace,
    pub platform: Platform,
    pub elements: &'a [AxElement],
}

impl<'a> ParseContext<'a> {
    pub fn new(frame_width: u32, frame_height: u32, platform: Platform) -> Self {
        Self { frame_width, frame_height, space: CoordinateSpace::Pixel, platform, elements: &[] }
    }

    fn scale_xy(&self, x: f64, y: f64) -> Result<(f64, f64), LineError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(LineError::InvalidArgs {
                verb: "coord".to_string(),
                reason: "non-finite coordinate".to_string(),
            });
        }
        let (sx, sy, bw, bh) = match self.space {
            CoordinateSpace::Pixel => (x, y, self.frame_width, self.frame_height),
            CoordinateSpace::Norm1000 => (
                x * (self.frame_width.saturating_sub(1)) as f64 / 1000.0,
                y * (self.frame_height.saturating_sub(1)) as f64 / 1000.0,
                self.frame_width,
                self.frame_height,
            ),
        };
        let (rx, ry) = (sx.round(), sy.round());
        if bw > 0 && bh > 0 && (rx < 0.0 || ry < 0.0 || rx >= bw as f64 || ry >= bh as f64) {
            return Err(LineError::OutOfBounds { x: rx as i64, y: ry as i64, w: bw, h: bh });
        }
        Ok((rx, ry))
    }

    fn validate_element(&self, n: u32) -> Result<&AxElement, LineError> {
        let el = self.elements.iter().find(|e| e.n == n).ok_or(LineError::UnknownElement(n))?;
        if !el.enabled {
            return Err(LineError::DisabledElement(n));
        }
        Ok(el)
    }
}

/// Incremental line-oriented streaming parser for model output.
#[derive(Debug, Default)]
pub struct LineParser {
    buffer: String,
    in_fence: bool,
}

impl LineParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a streamed text delta and returns completed parsed commands or errors.
    pub fn feed(&mut self, chunk: &str, ctx: &ParseContext<'_>) -> Vec<Result<Command, LineError>> {
        self.buffer.push_str(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.buffer.find('\n') {
            let line = self.buffer[..pos].to_string();
            self.buffer.drain(..=pos);
            if let Some(res) = self.handle_line(&line, ctx) {
                out.push(res);
            }
        }
        out
    }

    /// Flushes the final line (skipped if the stream was truncated mid-line).
    pub fn finish(
        &mut self,
        truncated: bool,
        ctx: &ParseContext<'_>,
    ) -> Vec<Result<Command, LineError>> {
        let tail = std::mem::take(&mut self.buffer);
        if truncated {
            return Vec::new();
        }
        self.handle_line(&tail, ctx).into_iter().collect()
    }

    fn handle_line(
        &mut self,
        raw: &str,
        ctx: &ParseContext<'_>,
    ) -> Option<Result<Command, LineError>> {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            self.in_fence = !self.in_fence;
            return None;
        }
        if trimmed.is_empty() {
            return None;
        }
        Some(parse_line(trimmed, ctx))
    }
}

pub fn strip_decorations(raw: &str) -> String {
    let mut s = raw.trim();
    // Strip markdown bullets or numbering prefixes like "- ", "* ", "1. "
    for prefix in ["- ", "* ", "• "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim();
            break;
        }
    }
    if let Some(dot) = s.find(". ")
        && dot > 0
        && s[..dot].bytes().all(|b| b.is_ascii_digit())
    {
        s = s[dot + 2..].trim();
    }
    // Strip surrounding inline backticks
    if s.len() >= 2 && s.starts_with('`') && s.ends_with('`') {
        s = s[1..s.len() - 1].trim();
    }
    // Normalize smart quotes to straight ASCII quotes only when ASCII double quotes
    // are absent, so nested CJK quotes inside `say "..."` / `done "..."` stay intact.
    let normalized =
        if s.contains('"') { s.to_string() } else { s.replace(['\u{201c}', '\u{201d}'], "\"") };
    normalized.replace(['\u{2018}', '\u{2019}'], "'")
}

fn parse_element_ref(tok: &str) -> Option<u32> {
    tok.strip_prefix('#')?.parse::<u32>().ok().filter(|n| *n >= 1)
}

fn parse_f64(tok: Option<&str>, verb: &str) -> Result<f64, LineError> {
    let raw = tok.ok_or_else(|| LineError::InvalidArgs {
        verb: verb.to_string(),
        reason: "missing number".to_string(),
    })?;
    let s = raw.strip_suffix(',').unwrap_or(raw);
    s.parse::<f64>().map_err(|_| LineError::InvalidArgs {
        verb: verb.to_string(),
        reason: format!("invalid number: {raw}"),
    })
}

fn parse_quoted_with_tail(args: &str) -> Result<(String, &str), LineError> {
    let trimmed = args.trim();
    let after_open = trimmed.strip_prefix('"').ok_or(LineError::UnterminatedQuote)?;
    let mut out = String::new();
    let mut chars = after_open.char_indices();
    while let Some((idx, c)) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, '"')) => out.push('"'),
                Some((_, '\\')) => out.push('\\'),
                Some((_, other)) => out.push(other),
                None => return Err(LineError::UnterminatedQuote),
            }
        } else if c == '"' {
            return Ok((out, &after_open[idx + 1..]));
        } else {
            out.push(c);
        }
    }
    Err(LineError::UnterminatedQuote)
}

fn extract_quoted_or_rest(args: &str) -> Result<String, LineError> {
    let trimmed = args.trim();
    if trimmed.starts_with('"') {
        let (out, tail) = parse_quoted_with_tail(trimmed)?;
        if !tail.trim().is_empty() {
            return Err(LineError::InvalidArgs {
                verb: "quote".to_string(),
                reason: "unexpected trailing text after closing quote".to_string(),
            });
        }
        Ok(out)
    } else if trimmed.starts_with(['\u{201c}', '\u{201d}']) {
        Err(LineError::UnterminatedQuote)
    } else {
        Ok(trimmed.to_string())
    }
}

fn extract_display_text(args: &str) -> Result<String, LineError> {
    match extract_quoted_or_rest(args) {
        Ok(text) => Ok(text),
        Err(LineError::InvalidArgs { verb, .. }) if verb == "quote" => {
            let trimmed = args.trim();
            if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
                let inner = &trimmed[1..trimmed.len() - 1];
                let mut out = String::with_capacity(inner.len());
                let mut chars = inner.chars();
                while let Some(c) = chars.next() {
                    if c == '\\' {
                        match chars.next() {
                            Some('n') => out.push('\n'),
                            Some('t') => out.push('\t'),
                            Some('r') => out.push('\r'),
                            Some('"') => out.push('"'),
                            Some('\\') => out.push('\\'),
                            Some(other) => out.push(other),
                            None => return Err(LineError::UnterminatedQuote),
                        }
                    } else {
                        out.push(c);
                    }
                }
                Ok(out)
            } else {
                Err(LineError::InvalidArgs {
                    verb,
                    reason: "unexpected trailing text after closing quote".to_string(),
                })
            }
        }
        Err(err) => Err(err),
    }
}

/// Parses a single canonical command line into a strongly-typed `Command`.
pub fn parse_line(raw: &str, ctx: &ParseContext<'_>) -> Result<Command, LineError> {
    let cleaned = strip_decorations(raw);
    if cleaned.is_empty() {
        return Err(LineError::Empty);
    }

    // Handle function-call syntax like `click(100, 200)` without corrupting commas in quotes.
    let normalized = if let Some(open) = cleaned.find('(')
        && cleaned.ends_with(')')
        && cleaned[..open].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        let verb = &cleaned[..open];
        let inner = &cleaned[open + 1..cleaned.len() - 1];
        let mut rebuilt = String::with_capacity(inner.len());
        let mut in_quote = false;
        let mut escaped = false;
        for ch in inner.chars() {
            if escaped {
                rebuilt.push(ch);
                escaped = false;
            } else if ch == '\\' && in_quote {
                rebuilt.push(ch);
                escaped = true;
            } else if ch == '"' {
                in_quote = !in_quote;
                rebuilt.push(ch);
            } else if ch == ',' && !in_quote {
                rebuilt.push(' ');
            } else {
                rebuilt.push(ch);
            }
        }
        format!("{verb} {rebuilt}")
    } else {
        cleaned
    };

    let (raw_verb, rest) = match normalized.split_once(char::is_whitespace) {
        Some((v, r)) => (v.to_ascii_lowercase(), r.trim()),
        None => (normalized.to_ascii_lowercase(), ""),
    };

    let verb = match raw_verb.as_str() {
        "left_click" | "tap" => "click",
        "dblclick" | "double_click" => "double",
        "hotkey" | "key" => "press",
        "speak" => "say",
        "finish" => "done",
        "ink" => return parse_draw_line(rest, ctx),
        other => other,
    };

    let toks: Vec<&str> = rest.split_whitespace().collect();

    match verb {
        "move" => {
            let x = parse_f64(toks.first().copied(), verb)?;
            let y = parse_f64(toks.get(1).copied(), verb)?;
            let (sx, sy) = ctx.scale_xy(x, y)?;
            Ok(Command::Move { x: sx, y: sy })
        }
        "click" => {
            let x = parse_f64(toks.first().copied(), verb)?;
            let y = parse_f64(toks.get(1).copied(), verb)?;
            let (sx, sy) = ctx.scale_xy(x, y)?;
            let mut button = MouseButton::Left;
            let mut count = 1u8;
            for t in toks.iter().skip(2) {
                match t.to_ascii_lowercase().as_str() {
                    "left" => button = MouseButton::Left,
                    "right" => button = MouseButton::Right,
                    "middle" => button = MouseButton::Middle,
                    "x2" => count = 2,
                    "x3" => count = 3,
                    _ => {}
                }
            }
            Ok(Command::Click { x: sx, y: sy, button, count })
        }
        "double" => {
            let x = parse_f64(toks.first().copied(), verb)?;
            let y = parse_f64(toks.get(1).copied(), verb)?;
            let (sx, sy) = ctx.scale_xy(x, y)?;
            Ok(Command::DoubleClick { x: sx, y: sy })
        }
        "drag" => {
            let (x1, y1) = ctx.scale_xy(
                parse_f64(toks.first().copied(), verb)?,
                parse_f64(toks.get(1).copied(), verb)?,
            )?;
            let (x2, y2) = ctx.scale_xy(
                parse_f64(toks.get(2).copied(), verb)?,
                parse_f64(toks.get(3).copied(), verb)?,
            )?;
            Ok(Command::Drag { x1, y1, x2, y2 })
        }
        "scroll" => {
            let (sx, sy) = ctx.scale_xy(
                parse_f64(toks.first().copied(), verb)?,
                parse_f64(toks.get(1).copied(), verb)?,
            )?;
            let dx = parse_f64(toks.get(2).copied(), verb)?;
            let dy = parse_f64(toks.get(3).copied(), verb)?;
            if !dx.is_finite() || !dy.is_finite() {
                return Err(LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: "non-finite scroll delta".to_string(),
                });
            }
            Ok(Command::Scroll { x: sx, y: sy, dx, dy })
        }
        "type" => {
            if let Some(first) = toks.first()
                && let Some(n) = parse_element_ref(first)
            {
                let _ = ctx.validate_element(n)?;
                let after = rest[first.len()..].trim();
                let text = extract_quoted_or_rest(after)?;
                return Ok(Command::ElementType { n, text });
            }
            let text = extract_quoted_or_rest(rest)?;
            Ok(Command::Type { text })
        }
        "press" => {
            if let Some(first) = toks.first()
                && let Some(n) = parse_element_ref(first)
            {
                let _ = ctx.validate_element(n)?;
                return Ok(Command::ElementPress { n });
            }
            let combo = parse_combo(rest, ctx.platform).map_err(|e| LineError::InvalidArgs {
                verb: verb.to_string(),
                reason: e.to_string(),
            })?;
            Ok(Command::Press { combo })
        }
        "focus" => {
            let n = toks.first().and_then(|t| parse_element_ref(t)).ok_or_else(|| {
                LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: "expected element ref #N".to_string(),
                }
            })?;
            let _ = ctx.validate_element(n)?;
            Ok(Command::ElementFocus { n })
        }
        "hold" => {
            let target = if rest.eq_ignore_ascii_case("mouse") {
                HoldTarget::Mouse
            } else {
                let k = crate::keys::normalize_key(rest, ctx.platform).map_err(|e| {
                    LineError::InvalidArgs { verb: verb.to_string(), reason: e.to_string() }
                })?;
                HoldTarget::Key(k)
            };
            Ok(Command::Hold { target })
        }
        "release" => {
            let target = if rest.eq_ignore_ascii_case("mouse") {
                ReleaseTarget::Mouse
            } else if rest.eq_ignore_ascii_case("all") {
                ReleaseTarget::All
            } else {
                let k = crate::keys::normalize_key(rest, ctx.platform).map_err(|e| {
                    LineError::InvalidArgs { verb: verb.to_string(), reason: e.to_string() }
                })?;
                ReleaseTarget::Key(k)
            };
            Ok(Command::Release { target })
        }
        "wait" => {
            let tok = toks.first().copied().ok_or_else(|| LineError::InvalidArgs {
                verb: verb.to_string(),
                reason: "expected integer ms or duration (e.g. 2000, 1500ms, 2s)".to_string(),
            })?;
            let lower = tok.to_ascii_lowercase();
            let ms = if let Some(raw_ms) = lower.strip_suffix("ms") {
                if raw_ms.is_empty() {
                    return Err(LineError::InvalidArgs {
                        verb: verb.to_string(),
                        reason: "empty ms duration".to_string(),
                    });
                }
                raw_ms.parse::<u64>().map_err(|_| LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: format!("invalid ms duration: {tok}"),
                })?
            } else if let Some(raw_s) = lower.strip_suffix('s') {
                if raw_s.is_empty() {
                    return Err(LineError::InvalidArgs {
                        verb: verb.to_string(),
                        reason: "empty seconds duration".to_string(),
                    });
                }
                let secs = raw_s.parse::<f64>().map_err(|_| LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: format!("invalid seconds duration: {tok}"),
                })?;
                if !secs.is_finite() || secs <= 0.0 {
                    return Err(LineError::InvalidArgs {
                        verb: verb.to_string(),
                        reason: format!("seconds duration must be finite and positive: {tok}"),
                    });
                }
                let scaled = secs * 1000.0;
                if !scaled.is_finite() {
                    return Err(LineError::InvalidArgs {
                        verb: verb.to_string(),
                        reason: format!("seconds duration out of range: {tok}"),
                    });
                }
                scaled.min(30_000.0).round() as u64
            } else {
                tok.parse::<u64>().map_err(|_| LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: "expected integer ms".to_string(),
                })?
            };
            Ok(Command::Wait { ms: ms.min(30_000) })
        }
        "open" => {
            let target = extract_quoted_or_rest(rest)?;
            validate_open_target(&target).map_err(|e| LineError::InvalidArgs {
                verb: verb.to_string(),
                reason: e.to_string(),
            })?;
            Ok(Command::Open { target })
        }
        "copy" | "inspect" => {
            let (sx, sy) = ctx.scale_xy(
                parse_f64(toks.first().copied(), verb)?,
                parse_f64(toks.get(1).copied(), verb)?,
            )?;
            let raw_w = parse_f64(toks.get(2).copied(), verb)?;
            let raw_h = parse_f64(toks.get(3).copied(), verb)?;
            if !raw_w.is_finite() || !raw_h.is_finite() || raw_w <= 0.0 || raw_h <= 0.0 {
                return Err(LineError::InvalidArgs {
                    verb: verb.to_string(),
                    reason: "width and height must be finite and positive".to_string(),
                });
            }
            let (w, h) = match ctx.space {
                CoordinateSpace::Pixel => (raw_w, raw_h),
                CoordinateSpace::Norm1000 => (
                    (raw_w * ctx.frame_width as f64 / 1000.0).round().max(1.0),
                    (raw_h * ctx.frame_height as f64 / 1000.0).round().max(1.0),
                ),
            };
            let rect = Rect::new(sx, sy, w, h);
            if verb == "copy" { Ok(Command::Copy { rect }) } else { Ok(Command::Inspect { rect }) }
        }
        "say" => Ok(Command::Say { text: extract_display_text(rest)? }),
        "done" => Ok(Command::Done { summary: extract_display_text(rest)? }),
        "note" => Ok(Command::Note { text: extract_display_text(rest)? }),
        "task" => {
            let op = match toks.first().map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("delegate") => TaskOp::Delegate,
                Some("add") => TaskOp::Add,
                Some("status") => TaskOp::Status,
                Some("stop") => TaskOp::Stop,
                _ => {
                    return Err(LineError::InvalidArgs {
                        verb: verb.to_string(),
                        reason: "expected delegate|add|status|stop".to_string(),
                    });
                }
            };
            let after = rest.split_once(char::is_whitespace).map(|(_, r)| r).unwrap_or("");
            Ok(Command::Task { op, text: extract_quoted_or_rest(after)? })
        }
        "point" => {
            if let Some(first) = toks.first()
                && let Some(n) = parse_element_ref(first)
            {
                let el = ctx.validate_element(n)?;
                let c = el.frame.center();
                return Ok(Command::Point { x: c.x, y: c.y, element: Some(n) });
            }
            let (sx, sy) = ctx.scale_xy(
                parse_f64(toks.first().copied(), verb)?,
                parse_f64(toks.get(1).copied(), verb)?,
            )?;
            Ok(Command::Point { x: sx, y: sy, element: None })
        }
        "box" | "highlight" | "circle" | "ellipse" | "line" | "arrow" | "step" | "label"
        | "card" | "answer" | "text" | "clear" | "erase" => parse_draw_line(&normalized, ctx),
        other => Err(LineError::UnknownVerb(other.to_string())),
    }
}

fn parse_draw_line(raw: &str, ctx: &ParseContext<'_>) -> Result<Command, LineError> {
    let (v, rest) = match raw.trim().split_once(char::is_whitespace) {
        Some((v, r)) => (v.to_ascii_lowercase(), r.trim()),
        None => (raw.trim().to_ascii_lowercase(), ""),
    };
    let shape = match v.as_str() {
        "box" => DrawShape::Box,
        "highlight" => DrawShape::Highlight,
        "circle" => DrawShape::Circle,
        "ellipse" => DrawShape::Ellipse,
        "line" => DrawShape::Line,
        "arrow" => DrawShape::Arrow,
        "step" => DrawShape::Step,
        "label" => DrawShape::Label,
        "card" => DrawShape::Card,
        "answer" => DrawShape::Answer,
        "text" => DrawShape::Text,
        "clear" => DrawShape::Clear,
        "erase" => DrawShape::Erase,
        other => return Err(LineError::UnknownVerb(other.to_string())),
    };
    let (prefix, text, tail_keep) = if let Some(q) = rest.find('"') {
        let (quoted, tail) = parse_quoted_with_tail(&rest[q..])?;
        let mut tail_keep = false;
        for tok in tail.split_whitespace() {
            if tok == "keep" {
                tail_keep = true;
            } else {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: format!("unexpected trailing token after closing quote: {tok}"),
                });
            }
        }
        (&rest[..q], Some(quoted), tail_keep)
    } else {
        (rest, None, false)
    };
    let keep = tail_keep || prefix.split_whitespace().any(|t| t == "keep");
    let toks: Vec<&str> = prefix.split_whitespace().filter(|t| *t != "keep").collect();
    let mut element = None;
    let mut step_number = None;
    let mut target_rect = None;
    let mut from = None;
    let mut to = None;

    match shape {
        DrawShape::Step => {
            let num = toks.first().and_then(|t| t.parse::<u32>().ok()).ok_or_else(|| {
                LineError::InvalidArgs {
                    verb: v.clone(),
                    reason: "expected positive step number".to_string(),
                }
            })?;
            if num == 0 || num > 99 {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: "step number must be between 1 and 99".to_string(),
                });
            }
            step_number = Some(num);
            if let Some(target_tok) = toks.get(1)
                && let Some(n) = parse_element_ref(target_tok)
            {
                let el = ctx.validate_element(n)?;
                element = Some(n);
                let c = el.frame.center();
                target_rect = Some(Rect::new(c.x - 16.0, c.y - 16.0, 32.0, 32.0));
            } else {
                let (sx, sy) = ctx.scale_xy(
                    parse_f64(toks.get(1).copied(), &v)?,
                    parse_f64(toks.get(2).copied(), &v)?,
                )?;
                target_rect = Some(Rect::new(sx - 16.0, sy - 16.0, 32.0, 32.0));
            }
        }
        DrawShape::Answer | DrawShape::Card => {
            if text.as_deref().is_none_or(|t| t.trim().is_empty()) {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: "answer/card requires non-empty quoted text".to_string(),
                });
            }
            if toks.is_empty() {
                target_rect = Some(Rect::new(40.0, 96.0, 340.0, 120.0));
            } else if toks.len() >= 2 {
                let (sx, sy) =
                    ctx.scale_xy(parse_f64(Some(toks[0]), &v)?, parse_f64(Some(toks[1]), &v)?)?;
                target_rect = Some(Rect::new(sx, sy, 340.0, 120.0));
            } else {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: "expected optional x y coordinates".to_string(),
                });
            }
        }
        DrawShape::Arrow | DrawShape::Line => {
            if toks.len() >= 4 {
                let (x1, y1) =
                    ctx.scale_xy(parse_f64(Some(toks[0]), &v)?, parse_f64(Some(toks[1]), &v)?)?;
                let (x2, y2) =
                    ctx.scale_xy(parse_f64(Some(toks[2]), &v)?, parse_f64(Some(toks[3]), &v)?)?;
                from = Some(Point::new(x1, y1));
                to = Some(Point::new(x2, y2));
                target_rect = Some(Rect::new(
                    x1.min(x2),
                    y1.min(y2),
                    (x2 - x1).abs().max(1.0),
                    (y2 - y1).abs().max(1.0),
                ));
            } else {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: "expected x1 y1 x2 y2".to_string(),
                });
            }
        }
        _ => {
            if let Some(first) = toks.first()
                && let Some(n) = parse_element_ref(first)
            {
                let el = ctx.validate_element(n)?;
                element = Some(n);
                target_rect = Some(el.frame);
            } else if shape == DrawShape::Circle && toks.len() == 3 {
                let (x, y) =
                    ctx.scale_xy(parse_f64(Some(toks[0]), &v)?, parse_f64(Some(toks[1]), &v)?)?;
                let raw_r = parse_f64(Some(toks[2]), &v)?;
                if !raw_r.is_finite() || raw_r <= 0.0 {
                    return Err(LineError::InvalidArgs {
                        verb: v,
                        reason: "circle radius must be finite and positive".to_string(),
                    });
                }
                let r = match ctx.space {
                    CoordinateSpace::Pixel => raw_r,
                    CoordinateSpace::Norm1000 => {
                        raw_r * ctx.frame_width.min(ctx.frame_height) as f64 / 1000.0
                    }
                };
                target_rect = Some(Rect::new((x - r).max(0.0), (y - r).max(0.0), r * 2.0, r * 2.0));
            } else if matches!(shape, DrawShape::Label | DrawShape::Text) && toks.len() >= 2 {
                let (x, y) =
                    ctx.scale_xy(parse_f64(Some(toks[0]), &v)?, parse_f64(Some(toks[1]), &v)?)?;
                target_rect = Some(Rect::new(x, y, 180.0, 28.0));
            } else if matches!(
                shape,
                DrawShape::Box | DrawShape::Highlight | DrawShape::Circle | DrawShape::Ellipse
            ) && toks.len() >= 4
            {
                let (x, y) =
                    ctx.scale_xy(parse_f64(Some(toks[0]), &v)?, parse_f64(Some(toks[1]), &v)?)?;
                let w = parse_f64(Some(toks[2]), &v)?;
                let h = parse_f64(Some(toks[3]), &v)?;
                if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
                    return Err(LineError::InvalidArgs {
                        verb: v,
                        reason: "draw dimensions must be finite and positive".to_string(),
                    });
                }
                target_rect = Some(Rect::new(x, y, w, h));
            } else if matches!(
                shape,
                DrawShape::Box | DrawShape::Highlight | DrawShape::Circle | DrawShape::Ellipse
            ) {
                return Err(LineError::InvalidArgs {
                    verb: v,
                    reason: "expected #element or x y w h".to_string(),
                });
            }
        }
    }
    Ok(Command::Draw(DrawCommand {
        shape,
        target_rect,
        from,
        to,
        element,
        step_number,
        text,
        color: None,
        keep,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_el(n: u32, enabled: bool) -> AxElement {
        AxElement {
            n,
            role: "AXButton".to_string(),
            title: Some("Search".to_string()),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new(100.0, 200.0, 80.0, 30.0),
            enabled,
            layer: None,
        }
    }

    #[test]
    fn parses_core_commands_and_norm1000() {
        let els = vec![sample_el(1, true), sample_el(2, false)];
        let ctx = ParseContext {
            frame_width: 1280,
            frame_height: 800,
            space: CoordinateSpace::Norm1000,
            platform: Platform::Macos,
            elements: &els,
        };
        let cmd = parse_line("- `click(500, 500)`", &ctx).unwrap();
        assert!(
            matches!(cmd, Command::Click { x, y, .. } if (x - 640.0).abs() <= 1.0 && (y - 400.0).abs() <= 1.0)
        );
        assert!(matches!(parse_line("press #1", &ctx), Ok(Command::ElementPress { n: 1 })));
        assert_eq!(parse_line("press #2", &ctx), Err(LineError::DisabledElement(2)));
        assert!(matches!(
            parse_line("open \"file:///etc/passwd\"", &ctx),
            Err(LineError::InvalidArgs { .. })
        ));
    }

    #[test]
    fn streaming_parser_drops_truncated_tail() {
        let ctx = ParseContext::new(1280, 800, Platform::Macos);
        let mut p = LineParser::new();
        let a = p.feed("move 10 20\nclick 64", &ctx);
        assert_eq!(a.len(), 1);
        assert!(matches!(a[0], Ok(Command::Move { x: 10.0, y: 20.0 })));
        let b = p.finish(true, &ctx);
        assert!(b.is_empty());
    }

    #[test]
    fn parses_tutoring_draw_commands_and_rejects_invalid_args() {
        let els = vec![sample_el(1, true)];
        let ctx = ParseContext {
            frame_width: 1280,
            frame_height: 800,
            space: CoordinateSpace::Pixel,
            platform: Platform::Macos,
            elements: &els,
        };
        let step = parse_line("step 2 #1 \"Click Search\"", &ctx).unwrap();
        assert!(matches!(
            step,
            Command::Draw(d) if d.shape == DrawShape::Step && d.step_number == Some(2) && d.element == Some(1)
        ));
        assert!(parse_line("step 0 100 100 \"Bad\"", &ctx).is_err());

        let ans = parse_line("answer \"Try Cmd+K\" keep", &ctx).unwrap();
        assert!(matches!(
            ans,
            Command::Draw(d) if d.shape == DrawShape::Answer && d.keep && d.text.as_deref() == Some("Try Cmd+K")
        ));
        let ans_no_keep = parse_line("answer \"Just keep reading\"", &ctx).unwrap();
        assert!(matches!(
            ans_no_keep,
            Command::Draw(d) if d.shape == DrawShape::Answer && !d.keep && d.text.as_deref() == Some("Just keep reading")
        ));
        assert!(parse_line("answer \"Try Cmd+K\" extra", &ctx).is_err());
        assert!(parse_line("answer 100 \"Bad partial\"", &ctx).is_err());
        assert!(parse_line("answer 10 20", &ctx).is_err());
        assert!(parse_line("card \"Helpful tip\"", &ctx).is_ok());
        assert!(parse_line("step 100 100 100 \"Too big\"", &ctx).is_err());
        assert!(parse_line("box 10 20 -50 30", &ctx).is_err());
        assert!(parse_line("box 10 20", &ctx).is_err());
        assert!(matches!(
            parse_line("highlight #1", &ctx),
            Ok(Command::Draw(d)) if d.shape == DrawShape::Highlight && d.element == Some(1)
        ));
        let arrow = parse_line("arrow 10 20 110 120 \"Here\"", &ctx).unwrap();
        assert!(matches!(
            arrow,
            Command::Draw(d) if d.shape == DrawShape::Arrow && d.from == Some(Point::new(10.0, 20.0)) && d.to == Some(Point::new(110.0, 120.0))
        ));
        assert!(parse_line("arrow 10 20", &ctx).is_err());
        let circle = parse_line("circle 200 150 30", &ctx).unwrap();
        assert!(matches!(
            circle,
            Command::Draw(d) if d.shape == DrawShape::Circle && d.target_rect == Some(Rect::new(170.0, 120.0, 60.0, 60.0))
        ));
        let label = parse_line("label 50 60 \"Start\"", &ctx).unwrap();
        assert!(matches!(
            label,
            Command::Draw(d) if d.shape == DrawShape::Label && d.text.as_deref() == Some("Start")
        ));
    }

    #[test]
    fn preserves_inner_smart_quotes_and_normalizes_outer_smart_quotes() {
        let ctx = ParseContext::new(1280, 800, Platform::Macos);
        assert_eq!(
            parse_line("say \"请先在“系统设置”中开启“屏幕录制”权限\"", &ctx),
            Ok(Command::Say {
                text: "请先在“系统设置”中开启“屏幕录制”权限".to_string()
            })
        );
        assert_eq!(
            parse_line("done \"无法打开“计算器”\"", &ctx),
            Ok(Command::Done { summary: "无法打开“计算器”".to_string() })
        );
        assert_eq!(parse_line("say “你好”", &ctx), Ok(Command::Say { text: "你好".to_string() }));
        assert!(matches!(
            parse_line("open \"Safari\" extra", &ctx),
            Err(LineError::InvalidArgs { verb, .. }) if verb == "quote"
        ));
        assert_eq!(
            parse_line("open “javascript:alert(1)\"", &ctx),
            Err(LineError::UnterminatedQuote)
        );
    }

    #[test]
    fn tolerates_benign_display_quotes_commas_and_wait_units_fail_closed_on_mutating() {
        let ctx = ParseContext::new(1280, 800, Platform::Macos);
        // Display-only verbs allow escaped or unescaped inner ASCII quotes when outer quotes match.
        assert_eq!(
            parse_line("done \"已在百度搜索 \\\"AI新闻\\\"\"", &ctx),
            Ok(Command::Done { summary: "已在百度搜索 \"AI新闻\"".to_string() })
        );
        assert_eq!(
            parse_line("done \"已在百度搜索 \"AI新闻\"\"", &ctx),
            Ok(Command::Done { summary: "已在百度搜索 \"AI新闻\"".to_string() })
        );
        assert_eq!(
            parse_line("say \"点击 \"搜索\" 按钮\"", &ctx),
            Ok(Command::Say { text: "点击 \"搜索\" 按钮".to_string() })
        );
        assert_eq!(
            parse_line("note \"关键词 \"AI新闻\"\"", &ctx),
            Ok(Command::Note { text: "关键词 \"AI新闻\"".to_string() })
        );
        // Trailing lone backslash or missing closing quote inside display text still fails closed.
        assert!(parse_line("say \"a \"b\"\\", &ctx).is_err());
        assert_eq!(parse_line("say \"a \\\"", &ctx), Err(LineError::UnterminatedQuote));

        // Optional trailing commas on numeric coordinates.
        assert_eq!(
            parse_line("click 500, 300", &ctx),
            Ok(Command::Click { x: 500.0, y: 300.0, button: MouseButton::Left, count: 1 })
        );
        assert_eq!(
            parse_line("scroll 500, 300, 0, -5", &ctx),
            Ok(Command::Scroll { x: 500.0, y: 300.0, dx: 0.0, dy: -5.0 })
        );

        // Wait duration units.
        assert_eq!(parse_line("wait 2000ms", &ctx), Ok(Command::Wait { ms: 2000 }));
        assert_eq!(parse_line("wait 2s", &ctx), Ok(Command::Wait { ms: 2000 }));
        assert_eq!(parse_line("wait 1.5S", &ctx), Ok(Command::Wait { ms: 1500 }));
        assert_eq!(parse_line("wait 99s", &ctx), Ok(Command::Wait { ms: 30_000 }));
        assert!(parse_line("wait -1s", &ctx).is_err());
        assert!(parse_line("wait 0s", &ctx).is_err());
        assert!(parse_line("wait NaNs", &ctx).is_err());
        assert!(parse_line("wait infs", &ctx).is_err());
        assert!(parse_line("wait 1e308s", &ctx).is_err());
        assert!(parse_line("wait ms", &ctx).is_err());
        assert!(parse_line("wait s", &ctx).is_err());
        assert!(parse_line("wait abc", &ctx).is_err());

        // Security invariants for mutating verbs remain strictly enforced.
        assert!(matches!(
            parse_line("open \"Safari\" extra", &ctx),
            Err(LineError::InvalidArgs { verb, .. }) if verb == "quote"
        ));
        assert_eq!(
            parse_line("open “javascript:alert(1)\"", &ctx),
            Err(LineError::UnterminatedQuote)
        );
        assert!(matches!(
            parse_line("type \"a\" extra", &ctx),
            Err(LineError::InvalidArgs { verb, .. }) if verb == "quote"
        ));
    }
}
