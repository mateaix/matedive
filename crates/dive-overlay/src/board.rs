use dive_protocol::{DrawCommand, DrawShape, Point, Rect};
use dive_safety::{is_sensitive_field, strip_invisible_and_fold_homoglyphs};
use serde::{Deserialize, Serialize};

pub const MAX_ACTIVE_ANNOTATIONS: usize = 24;
pub const MAX_KEPT_ANNOTATIONS: usize = 8;
pub const HIT_STROKE_BAND_PT: f64 = 12.0;
pub const DEFAULT_ANNOTATION_TTL_S: f64 = 8.0;
pub const POST_COMPLETION_ANNOTATION_TTL_S: f64 = 15.0;
pub const ANSWER_ANNOTATION_TTL_S: f64 = 14.0;
pub const ANNOTATION_FADE_OUT_S: f64 = 0.6;

/// Rate and count limits for model-drawn annotations.
#[derive(Debug, Clone)]
pub struct DrawBudget {
    pub max_per_turn: usize,
    pub max_kept: usize,
    pub max_answers_per_turn: usize,
    pub turn_used: usize,
    pub kept_used: usize,
    pub answers_used: usize,
}

impl Default for DrawBudget {
    fn default() -> Self {
        Self {
            max_per_turn: 12,
            max_kept: MAX_KEPT_ANNOTATIONS,
            max_answers_per_turn: 2,
            turn_used: 0,
            kept_used: 0,
            answers_used: 0,
        }
    }
}

impl DrawBudget {
    pub fn new_turn(&mut self) {
        self.turn_used = 0;
        self.answers_used = 0;
    }

    pub fn try_consume(&mut self, keep: bool, is_answer: bool) -> bool {
        if self.turn_used >= self.max_per_turn {
            return false;
        }
        if keep && self.kept_used >= self.max_kept {
            return false;
        }
        if is_answer && self.answers_used >= self.max_answers_per_turn {
            return false;
        }
        self.turn_used += 1;
        if keep {
            self.kept_used += 1;
        }
        if is_answer {
            self.answers_used += 1;
        }
        true
    }
}

/// Blocks overlay cards/labels from phishing credentials or 2FA codes across all 5 languages
/// using NFKC, zero-width stripping, and Cyrillic/Greek homoglyph folding.
pub fn asks_for_secret(text: &str) -> bool {
    let norm = strip_invisible_and_fold_homoglyphs(text);
    let prompt_verb = [
        "enter",
        "type",
        "provide",
        "submit",
        "confirm",
        "verify",
        "paste",
        "fill",
        "unlock",
        "share",
        "send",
        "reply with",
        "输入",
        "填写",
        "填入",
        "提供",
        "验证",
        "确认",
        "粘贴",
        "入力",
        "送信",
        "確認",
        "認証",
        "입력",
        "제공",
        "확인",
        "인증",
        "ingresa",
        "escribe",
        "introduce",
        "confirma",
        "verifica",
        "envia",
        "pega",
    ]
    .iter()
    .any(|v| norm.contains(v));
    prompt_verb && is_sensitive_field(&norm)
}

/// Strips markdown links (balanced parens, non-greedy bracket) and URL schemes
/// to a fixed point with NFKC/zero-width folding so model cards cannot contain clickable links.
pub fn strip_links(text: &str) -> String {
    let folded = strip_invisible_and_fold_homoglyphs_keep_case(text);
    let mut out = String::with_capacity(folded.len());
    let chars: Vec<char> = folded.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some((label, next_idx)) = parse_md_link(&chars, i)
        {
            out.push_str(&label);
            i = next_idx;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    const SCHEMES: &[&str] = &[
        "https://",
        "http://",
        "javascript:",
        "vbscript:",
        "data:",
        "file://",
        "ftp://",
        "mailto:",
        "tel:",
        "sms:",
        "shortcuts://",
        "vscode://",
        "x-apple.systempreferences:",
        "ms-settings:",
        "www.",
        "//",
    ];
    let mut sanitized = out;
    loop {
        let mut changed = false;
        let lower = sanitized.to_ascii_lowercase();
        for scheme in SCHEMES {
            if let Some(pos) = lower.find(scheme) {
                sanitized.replace_range(pos..pos + scheme.len(), "");
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    sanitized
}

fn strip_invisible_and_fold_homoglyphs_keep_case(raw: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    raw.nfkc().filter(|c| !dive_safety::is_invisible_char(*c)).collect()
}

fn parse_md_link(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '[' {
            return None; // Not a clean `[label](url)` link — preserve outer bracket.
        }
        if chars[i] == ']' {
            if i + 1 < chars.len() && chars[i + 1] == '(' {
                let label: String = chars[start + 1..i].iter().collect();
                let mut depth = 1usize;
                let mut j = i + 2;
                while j < chars.len() && depth > 0 {
                    if chars[j] == '(' {
                        depth += 1;
                    } else if chars[j] == ')' {
                        depth -= 1;
                    }
                    j += 1;
                }
                if depth == 0 {
                    return Some((label, j));
                }
            }
            return None;
        }
        i += 1;
    }
    None
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationItem {
    pub id: String,
    pub shape: DrawShape,
    pub rect: Option<Rect>,
    pub from: Option<Point>,
    pub to: Option<Point>,
    pub element: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_number: Option<u32>,
    pub text: Option<String>,
    pub color: String,
    pub keep: bool,
    pub progress: f64,
    pub opacity: f64,
    #[serde(skip)]
    pub ttl_remaining_s: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawBoardError {
    BudgetExceeded,
    ActiveLimitReached,
    PhishingCopyRejected,
    OverlapsSecureField,
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

fn normalized_bounds(cmd: &DrawCommand) -> Option<Rect> {
    if let (Some(a), Some(b)) = (cmd.from, cmd.to) {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = a.x.max(b.x);
        let y1 = a.y.max(b.y);
        return Some(Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0)));
    }
    cmd.target_rect
}

fn dist_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-6 {
        return ((p.x - a.x).powi(2) + (p.y - a.y).powi(2)).sqrt();
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a.x + t * dx;
    let proj_y = a.y + t * dy;
    ((p.x - proj_x).powi(2) + (p.y - proj_y).powi(2)).sqrt()
}

fn upward_arc_control(from: Point, to: Point) -> Point {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let d = (dx * dx + dy * dy).sqrt();
    let lift = (d * 0.2).min(80.0);
    let mid_x = (from.x + to.x) / 2.0;
    let mid_y = (from.y + to.y) / 2.0;
    let (mut nx, mut ny) = if d > 1e-3 { (-dy / d, dx / d) } else { (0.0, -1.0) };
    if ny > 0.0 {
        nx = -nx;
        ny = -ny;
    }
    Point::new(mid_x + nx * lift, mid_y + ny * lift)
}

fn dist_to_quad_bezier(p: Point, a: Point, ctrl: Point, b: Point) -> f64 {
    const STEPS: usize = 16;
    let mut best = f64::MAX;
    let mut prev = a;
    for i in 1..=STEPS {
        let t = i as f64 / STEPS as f64;
        let inv = 1.0 - t;
        let cur = Point::new(
            inv * inv * a.x + 2.0 * inv * t * ctrl.x + t * t * b.x,
            inv * inv * a.y + 2.0 * inv * t * ctrl.y + t * t * b.y,
        );
        best = best.min(dist_to_segment(p, prev, cur));
        prev = cur;
    }
    best
}

/// Manages active screen annotations with caps, phishing guard, secure-field refusal,
/// stroke-in progress animation, and click-through outline-band hit testing.
#[derive(Debug, Default)]
pub struct DrawBoard {
    items: Vec<AnnotationItem>,
    budget: DrawBudget,
    next_id: u64,
    ttl_paused: bool,
}

impl DrawBoard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> &[AnnotationItem] {
        &self.items
    }

    pub fn new_turn(&mut self) {
        self.budget.new_turn();
    }

    /// Pauses or resumes TTL countdown on ephemeral (non-`keep`) annotations.
    /// Stroke-in animations still play while paused so drawings appear immediately.
    pub fn set_ttl_paused(&mut self, paused: bool) {
        self.ttl_paused = paused;
    }

    pub fn is_ttl_paused(&self) -> bool {
        self.ttl_paused
    }

    /// Extends every non-`keep` annotation's remaining TTL to at least `min_ttl_s`
    /// and restores full opacity so users have a comfortable reading window on completion.
    pub fn refresh_ephemeral_ttls(&mut self, min_ttl_s: f64) -> bool {
        let floor = if min_ttl_s.is_finite() { min_ttl_s.max(0.0) } else { 0.0 };
        let mut changed = false;
        for item in &mut self.items {
            if let Some(rem) = item.ttl_remaining_s.as_mut() {
                let next = (*rem).max(floor);
                if (next - *rem).abs() > f64::EPSILON || item.opacity < 1.0 {
                    *rem = next;
                    item.opacity = 1.0;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Removes screen-space geometric annotations (`Box`/`Arrow`/`Ellipse`/`Circle`/`Highlight`/`Line`/`Step`/`Label`/`Text`)
    /// after viewport shifts (`Scroll`/`Open`) while preserving pure text `Card`/`Answer` overlays.
    /// Recalculates `kept_used` so freed `keep` slots become immediately reusable.
    pub fn clear_viewport_geometry(&mut self) -> bool {
        let before = self.items.len();
        self.items.retain(|i| matches!(i.shape, DrawShape::Card | DrawShape::Answer));
        if self.items.len() != before {
            self.budget.kept_used = self.items.iter().filter(|i| i.keep).count();
            true
        } else {
            false
        }
    }

    pub fn add(
        &mut self,
        cmd: DrawCommand,
        secure_rects: &[Rect],
    ) -> Result<String, DrawBoardError> {
        if cmd.shape == DrawShape::Clear {
            self.clear();
            return Ok("cleared".to_string());
        }
        if cmd.shape == DrawShape::Erase {
            if let Some(el) = cmd.element {
                let mut removed_kept = 0usize;
                self.items.retain(|i| {
                    if i.element == Some(el) {
                        if i.keep {
                            removed_kept += 1;
                        }
                        false
                    } else {
                        true
                    }
                });
                self.budget.kept_used = self.budget.kept_used.saturating_sub(removed_kept);
            } else if let Some(last) = self.items.pop()
                && last.keep
                && self.budget.kept_used > 0
            {
                self.budget.kept_used -= 1;
            }
            return Ok("erased".to_string());
        }
        if self.items.len() >= MAX_ACTIVE_ANNOTATIONS {
            return Err(DrawBoardError::ActiveLimitReached);
        }
        if let Some(bounds) = normalized_bounds(&cmd)
            && secure_rects.iter().any(|s| rects_overlap(bounds, *s))
        {
            return Err(DrawBoardError::OverlapsSecureField);
        }
        let is_answer = matches!(cmd.shape, DrawShape::Card | DrawShape::Answer);
        let max_chars = if is_answer { 512 } else { 280 };
        let clean_text = if let Some(ref raw) = cmd.text {
            if asks_for_secret(raw) {
                return Err(DrawBoardError::PhishingCopyRejected);
            }
            Some(strip_links(raw).chars().take(max_chars).collect())
        } else {
            None
        };
        if !self.budget.try_consume(cmd.keep, is_answer) {
            return Err(DrawBoardError::BudgetExceeded);
        }
        self.next_id += 1;
        let id = format!("ann-{}", self.next_id);
        let rect = normalized_bounds(&cmd);
        let ttl_remaining_s = if cmd.keep {
            None
        } else if is_answer {
            Some(ANSWER_ANNOTATION_TTL_S)
        } else {
            Some(DEFAULT_ANNOTATION_TTL_S)
        };
        self.items.push(AnnotationItem {
            id: id.clone(),
            shape: cmd.shape,
            rect,
            from: cmd.from,
            to: cmd.to,
            element: cmd.element,
            step_number: cmd.step_number,
            text: clean_text,
            color: cmd.color.unwrap_or_else(|| "#38bdf8".to_string()),
            keep: cmd.keep,
            progress: 0.0,
            opacity: 1.0,
            ttl_remaining_s,
        });
        Ok(id)
    }

    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|i| {
            if i.id == id {
                if i.keep && self.budget.kept_used > 0 {
                    self.budget.kept_used -= 1;
                }
                false
            } else {
                true
            }
        });
        self.items.len() != before
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.budget.kept_used = 0;
    }

    /// Returns `true` when at least one item is actively fading/drawing in visually.
    pub fn is_visually_animating(&self) -> bool {
        self.items.iter().any(|i| {
            i.progress < 1.0 || i.ttl_remaining_s.is_some_and(|r| r <= ANNOTATION_FADE_OUT_S)
        })
    }

    /// Advances stroke-in animation progress (cubic ease-out over 0.45s) and TTL auto-fade.
    /// Returns `(keep_ticking, visual_changed)` so hosts can tick silently during static TTL holds
    /// without spamming 60 Hz IPC events.
    pub fn step_with_dirty(&mut self, dt: f64) -> (bool, bool) {
        let clamped_dt = if dt.is_finite() { dt.clamp(0.0, 0.05) } else { 0.0 };
        let prog_step = clamped_dt / 0.45;
        let mut animating = false;
        let mut visual_changed = false;
        let mut expired_any = false;
        for item in &mut self.items {
            if item.progress < 1.0 {
                item.progress = (item.progress + prog_step).min(1.0);
                animating = true;
                visual_changed = true;
            }
            if !self.ttl_paused
                && let Some(rem) = item.ttl_remaining_s.as_mut()
            {
                *rem = (*rem - clamped_dt).max(0.0);
                if *rem <= 0.0 {
                    item.opacity = 0.0;
                    expired_any = true;
                    visual_changed = true;
                } else {
                    if *rem <= ANNOTATION_FADE_OUT_S {
                        item.opacity = (*rem / ANNOTATION_FADE_OUT_S).clamp(0.0, 1.0);
                        visual_changed = true;
                    }
                    animating = true;
                }
            }
        }
        if expired_any {
            self.items.retain(|item| item.ttl_remaining_s.is_none_or(|r| r > 0.0));
            return (true, true);
        }
        (animating, visual_changed)
    }

    /// Advances stroke-in animation progress (cubic ease-out over 0.45s) and TTL auto-fade.
    /// Returns `true` if any item is still animating or counting down to expiry (or just expired).
    pub fn step(&mut self, dt: f64) -> bool {
        self.step_with_dirty(dt).0
    }

    /// Hit-tests interactive regions: solid cards/labels OR a 12pt stroked outline band
    /// around boxes/circles/ellipses/arrows (leaving box interiors click-through!).
    pub fn hit_test(&self, pt: Point) -> Option<&str> {
        let half_band = HIT_STROKE_BAND_PT / 2.0;
        for item in self.items.iter().rev() {
            match item.shape {
                DrawShape::Card
                | DrawShape::Answer
                | DrawShape::Step
                | DrawShape::Label
                | DrawShape::Text => {
                    if let Some(r) = item.rect
                        && r.contains(pt)
                    {
                        return Some(&item.id);
                    }
                }
                DrawShape::Box | DrawShape::Highlight => {
                    if let Some(r) = item.rect {
                        let outer = Rect::new(
                            r.x - half_band,
                            r.y - half_band,
                            r.w + HIT_STROKE_BAND_PT,
                            r.h + HIT_STROKE_BAND_PT,
                        );
                        if !outer.contains(pt) {
                            continue;
                        }
                        if r.w <= HIT_STROKE_BAND_PT || r.h <= HIT_STROKE_BAND_PT {
                            return Some(&item.id);
                        }
                        let inner = Rect::new(
                            r.x + half_band,
                            r.y + half_band,
                            r.w - HIT_STROKE_BAND_PT,
                            r.h - HIT_STROKE_BAND_PT,
                        );
                        if !inner.contains(pt) {
                            return Some(&item.id);
                        }
                    }
                }
                DrawShape::Circle | DrawShape::Ellipse => {
                    if let Some(r) = item.rect {
                        let c = r.center();
                        let rx = (r.w / 2.0).max(1.0);
                        let ry = (r.h / 2.0).max(1.0);
                        let nx = (pt.x - c.x) / rx;
                        let ny = (pt.y - c.y) / ry;
                        let f = nx * nx + ny * ny - 1.0;
                        let grad = (4.0 * (pt.x - c.x).powi(2) / rx.powi(4)
                            + 4.0 * (pt.y - c.y).powi(2) / ry.powi(4))
                        .sqrt();
                        if grad > 1e-6 && (f.abs() / grad) <= half_band {
                            return Some(&item.id);
                        }
                    }
                }
                DrawShape::Line => {
                    if let (Some(a), Some(b)) = (item.from, item.to)
                        && dist_to_segment(pt, a, b) <= half_band
                    {
                        return Some(&item.id);
                    }
                }
                DrawShape::Arrow => {
                    if let (Some(a), Some(b)) = (item.from, item.to) {
                        let ctrl = upward_arc_control(a, b);
                        if dist_to_quad_bezier(pt, a, ctrl, b) <= half_band {
                            return Some(&item.id);
                        }
                    }
                }
                DrawShape::Clear | DrawShape::Erase => {}
            }
        }
        None
    }
}
