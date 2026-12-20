//! Accessibility element table storage (last 8 tables), transient-layer ranking,
//! 1.0pt staleness validation, and fuzzy semantic target matching.

use dive_protocol::{AxElement, CoordinateSpace, DisplayGeometry, Mapping, Point};
use parking_lot::Mutex;
use std::collections::VecDeque;

pub const MAX_TABLES: usize = 8;
pub const MAX_ELEMENTS: usize = 150;
pub const STALE_TOLERANCE_PT: f64 = 1.0;

#[derive(Debug, Clone)]
pub struct ElementTable {
    pub id: String,
    pub frame_seq: u64,
    pub width: u32,
    pub height: u32,
    pub display: Option<DisplayGeometry>,
    pub elements: Vec<AxElement>,
}

impl ElementTable {
    fn global_to_shot(&self, pt: Point) -> Point {
        if let Some(disp) = &self.display
            && let Some(mapping) = Mapping::new(disp.clone(), self.width, self.height)
        {
            return mapping.to_shot(pt.x, pt.y);
        }
        pt
    }

    fn shot_to_global(&self, pt: Point) -> Point {
        if let Some(disp) = &self.display
            && let Some(mapping) = Mapping::new(disp.clone(), self.width, self.height)
        {
            return mapping.to_global(pt.x, pt.y);
        }
        pt
    }
    /// Formats compact prompt lines for the planner LLM (`#N role "name" @x,y`).
    /// Always projects global Quartz points into screenshot pixels (or `Norm1000`).
    pub fn prompt_lines(&self, space: CoordinateSpace) -> Vec<String> {
        self.elements
            .iter()
            .filter(|el| !el.is_secure_field())
            .take(MAX_ELEMENTS)
            .map(|el| {
                let c = self.global_to_shot(el.frame.center());
                let (x, y) = match space {
                    CoordinateSpace::Pixel => (c.x.round() as i64, c.y.round() as i64),
                    CoordinateSpace::Norm1000 => (
                        (c.x * 1000.0 / self.width.max(1) as f64).round() as i64,
                        (c.y * 1000.0 / self.height.max(1) as f64).round() as i64,
                    ),
                };
                let role = sanitize_ax_context(&el.role, 40).unwrap_or_else(|| "element".into());
                let full_name =
                    el.display_name().and_then(|s| sanitize_ax_context(s, 256)).unwrap_or_default();
                let name = full_name.chars().take(64).collect::<String>().trim_end().to_string();
                let dis = if el.enabled { "" } else { " (disabled)" };
                let layer = el
                    .layer
                    .map(|l| format!(" (in {l:?})"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let full_dlg = el.dialog.as_deref().and_then(|s| sanitize_ax_context(s, 256));
                let full_anc = el.ancestor.as_deref().and_then(|s| sanitize_ax_context(s, 256));
                let anc = full_anc
                    .filter(|s| {
                        !s.eq_ignore_ascii_case(&full_name)
                            && full_dlg.as_deref().is_none_or(|d| !s.eq_ignore_ascii_case(d))
                    })
                    .map(|s| s.chars().take(48).collect::<String>().trim_end().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(" in '{s}'"))
                    .unwrap_or_default();
                let dlg = full_dlg
                    .map(|s| s.chars().take(64).collect::<String>().trim_end().to_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(" dialog '{s}'"))
                    .unwrap_or_default();
                format!("#{} {} \"{}\" @{x},{y}{dis}{layer}{anc}{dlg}", el.n, role, name)
            })
            .collect()
    }
}

fn is_invisible_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Sanitizes an Accessibility label, ancestor, or dialog context string for single-line
/// prompt formatting. Strips quotes, angle brackets, Unicode bidi overrides, and zero-width
/// format characters; collapses control chars and whitespace; and bounds work before full
/// allocation so huge untrusted titles cannot trigger excessive memory usage.
pub fn sanitize_ax_context(raw: &str, max_chars: usize) -> Option<String> {
    if max_chars == 0 {
        return None;
    }
    let mut out = String::with_capacity(raw.len().min(max_chars.saturating_mul(4)));
    let mut out_chars = 0usize;
    let mut pending_space = false;
    for ch in raw.chars() {
        if is_invisible_format_char(ch) || matches!(ch, '\'' | '"' | '<' | '>') {
            continue;
        }
        if ch.is_control() || ch.is_whitespace() {
            if out_chars > 0 {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            if out_chars + 1 >= max_chars {
                break;
            }
            out.push(' ');
            out_chars += 1;
            pending_space = false;
        }
        if out_chars >= max_chars {
            break;
        }
        out.push(ch);
        out_chars += 1;
    }
    (!out.is_empty()).then_some(out)
}

/// Checks whether a live AX element drifted relative to a captured snapshot.
pub fn is_stale(snapshot: &AxElement, live: &AxElement) -> bool {
    if snapshot.role != live.role || snapshot.display_name() != live.display_name() {
        return true;
    }
    (snapshot.frame.x - live.frame.x).abs() > STALE_TOLERANCE_PT
        || (snapshot.frame.y - live.frame.y).abs() > STALE_TOLERANCE_PT
        || (snapshot.frame.w - live.frame.w).abs() > STALE_TOLERANCE_PT
        || (snapshot.frame.h - live.frame.h).abs() > STALE_TOLERANCE_PT
}

/// Ranks elements with transient layers (`menu`, `popover`, `sheet`, `dialog`) first,
/// enabled before disabled, then reading order (top-to-bottom 8pt rows, left-to-right).
pub fn rank_elements(elements: &mut [AxElement]) {
    elements.sort_by(|a, b| {
        let a_layer = u8::from(a.layer.is_none());
        let b_layer = u8::from(b.layer.is_none());
        let a_dis = u8::from(!a.enabled);
        let b_dis = u8::from(!b.enabled);
        let a_row = (a.frame.y / 8.0).floor() as i64;
        let b_row = (b.frame.y / 8.0).floor() as i64;
        (a_layer, a_dis, a_row, a.frame.x as i64, a.n).cmp(&(
            b_layer,
            b_dis,
            b_row,
            b.frame.x as i64,
            b.n,
        ))
    });
}

/// Stores the last 8 versioned element tables.
pub struct ElementTableStore {
    tables: Mutex<VecDeque<ElementTable>>,
}

impl Default for ElementTableStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ElementTableStore {
    pub fn new() -> Self {
        Self { tables: Mutex::new(VecDeque::new()) }
    }

    pub fn push(&self, mut table: ElementTable) {
        rank_elements(&mut table.elements);
        table.elements.truncate(MAX_ELEMENTS);
        let mut q = self.tables.lock();
        if q.len() >= MAX_TABLES {
            q.pop_front();
        }
        q.push_back(table);
    }

    pub fn latest(&self) -> Option<ElementTable> {
        self.tables.lock().back().cloned()
    }

    pub fn find(&self, table_id: &str) -> Option<ElementTable> {
        self.tables.lock().iter().rev().find(|t| t.id == table_id).cloned()
    }
}

fn tokenize_query(q_trim: &str) -> Vec<&str> {
    q_trim
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2 || !t.is_ascii())
        .collect()
}

/// Matches only the element's own identifying attributes (excludes inherited ancestor/dialog
/// context). Used by the fail-closed secure-field guard so a sibling button inside a `"Login"`
/// dialog is not falsely blocked by an unrelated password field inheriting the same dialog title.
fn query_matches_own_label_norm(el: &AxElement, q_trim: &str) -> i32 {
    if q_trim.is_empty() {
        return 0;
    }
    let display_lower = el.display_name().unwrap_or("").trim().to_lowercase();
    let hay = format!(
        "{} {} {} {} {}",
        el.role,
        el.title.as_deref().unwrap_or(""),
        el.label.as_deref().unwrap_or(""),
        el.placeholder.as_deref().unwrap_or(""),
        el.id.as_deref().unwrap_or("")
    )
    .to_lowercase();

    let mut score = 0i32;
    if !display_lower.is_empty() && display_lower == q_trim {
        score += 30;
    } else if !display_lower.is_empty() && display_lower.contains(q_trim) {
        score += 15;
    }
    for tok in tokenize_query(q_trim) {
        if hay.contains(tok) {
            score += 10;
        }
    }
    score
}

fn query_matches_element_norm(el: &AxElement, q_trim: &str) -> i32 {
    if q_trim.is_empty() {
        return 0;
    }
    let mut score = query_matches_own_label_norm(el, q_trim);
    let ctx =
        format!("{} {}", el.ancestor.as_deref().unwrap_or(""), el.dialog.as_deref().unwrap_or(""))
            .to_lowercase();
    if !ctx.trim().is_empty() {
        let ctx_words: Vec<&str> =
            ctx.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        for tok in q_trim.split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()) {
            let matched = if tok.chars().count() >= 2 || !tok.is_ascii() {
                ctx.contains(tok)
            } else {
                // Single-char ASCII tokens (e.g. "A", "B", "1", "2") require exact whole-word
                // match so "a" cannot hit inside "draft", while "Invoice A" vs "Invoice B" works.
                ctx_words.contains(&tok)
            };
            if matched {
                score += 6;
            }
        }
    }
    if score == 0 {
        return 0;
    }
    if el.layer.is_some() {
        score += 4;
    }
    score
}

fn query_matches_element(el: &AxElement, query: &str) -> i32 {
    query_matches_element_norm(el, &query.trim().to_lowercase())
}

/// Fuzzy token/role/layer matcher for semantic `@"description"` resolution.
/// Always skips disabled and secure/password fields (fail-closed).
pub fn match_ax<'a>(elements: &'a [AxElement], query: &str) -> Option<&'a AxElement> {
    let mut best: Option<(i32, &AxElement)> = None;
    for el in elements {
        if !el.enabled || el.is_secure_field() {
            continue;
        }
        let score = query_matches_element(el, query);
        if score == 0 {
            continue;
        }
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, el));
        }
    }
    best.map(|(_, el)| el)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundingTier {
    /// Tier 1: exact `#N` AX element reference or smallest-area hit test.
    AxExact,
    /// Tier 2: semantic `@"query"` / stale-recovery AX lookup.
    AxSemantic,
    /// Tier 3: visual pixel coordinate fallback when no AX element matches.
    VisualFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroundingError {
    NotFound,
    Disabled,
    SecureField,
    Stale,
    OutOfBounds,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundedTarget {
    pub point: Point,
    pub element_n: Option<u32>,
    pub tier: GroundingTier,
    pub confidence: f32,
}

/// 3-tier fail-closed grounding resolver mapping `#N`, `@"query"`, stale recovery,
/// and raw screenshot points into safe coordinates and element IDs.
pub struct Resolver;

impl Resolver {
    /// Tier 1: resolve an exact element ID `#n`, optionally verifying against a live AX snapshot.
    pub fn resolve_element(
        table: &ElementTable,
        n: u32,
        live: Option<&AxElement>,
    ) -> Result<GroundedTarget, GroundingError> {
        let el = table.elements.iter().find(|e| e.n == n).ok_or(GroundingError::NotFound)?;
        if el.is_secure_field() {
            return Err(GroundingError::SecureField);
        }
        if !el.enabled {
            return Err(GroundingError::Disabled);
        }
        if let Some(l) = live {
            if l.is_secure_field() {
                return Err(GroundingError::SecureField);
            }
            if !l.enabled {
                return Err(GroundingError::Disabled);
            }
            if is_stale(el, l) {
                return Err(GroundingError::Stale);
            }
        }
        let shot_pt = table.global_to_shot(el.frame.center());
        if !shot_pt.x.is_finite() || !shot_pt.y.is_finite() {
            return Err(GroundingError::OutOfBounds);
        }
        if table.width > 0
            && table.height > 0
            && (shot_pt.x < 0.0
                || shot_pt.y < 0.0
                || shot_pt.x >= table.width as f64
                || shot_pt.y >= table.height as f64)
        {
            return Err(GroundingError::OutOfBounds);
        }
        Ok(GroundedTarget {
            point: shot_pt,
            element_n: Some(el.n),
            tier: GroundingTier::AxExact,
            confidence: 1.0,
        })
    }

    /// Tier 2 -> Tier 3: resolve a semantic query against AX elements, failing closed on any
    /// matching secure field before falling back to a validated visual point if provided.
    pub fn resolve_semantic(
        table: &ElementTable,
        query: &str,
        fallback: Option<Point>,
    ) -> Result<GroundedTarget, GroundingError> {
        let q_trim = query.trim().to_lowercase();
        // Fail closed if the query matches any secure/password field's own identifying label.
        if table
            .elements
            .iter()
            .any(|el| el.is_secure_field() && query_matches_own_label_norm(el, &q_trim) > 0)
        {
            return Err(GroundingError::SecureField);
        }
        if let Some(el) = match_ax(&table.elements, query) {
            // If the non-secure hit only matched via inherited context while an unnamed secure
            // field also matches via context, fail closed instead of guessing.
            if query_matches_own_label_norm(el, &q_trim) == 0
                && table
                    .elements
                    .iter()
                    .any(|s| s.is_secure_field() && query_matches_element_norm(s, &q_trim) > 0)
            {
                return Err(GroundingError::SecureField);
            }
            return Ok(GroundedTarget {
                point: table.global_to_shot(el.frame.center()),
                element_n: Some(el.n),
                tier: GroundingTier::AxSemantic,
                confidence: 0.9,
            });
        }
        // Fail closed if an unnamed secure field matched via ancestor/dialog context (do not
        // fall through to a visual fallback coordinate).
        if table
            .elements
            .iter()
            .any(|el| el.is_secure_field() && query_matches_element_norm(el, &q_trim) > 0)
        {
            return Err(GroundingError::SecureField);
        }
        if let Some(pt) = fallback {
            if !pt.x.is_finite() || !pt.y.is_finite() {
                return Err(GroundingError::OutOfBounds);
            }
            if table.width > 0
                && table.height > 0
                && (pt.x < 0.0
                    || pt.y < 0.0
                    || pt.x >= table.width as f64
                    || pt.y >= table.height as f64)
            {
                return Err(GroundingError::OutOfBounds);
            }
            let global_pt = table.shot_to_global(pt);
            if table.elements.iter().any(|el| el.is_secure_field() && el.frame.contains(global_pt))
            {
                return Err(GroundingError::SecureField);
            }
            return Ok(GroundedTarget {
                point: pt,
                element_n: None,
                tier: GroundingTier::VisualFallback,
                confidence: 0.6,
            });
        }
        Err(GroundingError::NotFound)
    }

    /// Tier 2 recovery after an element went stale: match exact `id`, then `role` +
    /// `display_name()`, then fuzzy `match_ax` in the refreshed table.
    pub fn resolve_stale_recovery(
        snapshot: &AxElement,
        refreshed: &ElementTable,
    ) -> Result<GroundedTarget, GroundingError> {
        if snapshot.is_secure_field() {
            return Err(GroundingError::SecureField);
        }
        let has_ctx = snapshot.ancestor.is_some() || snapshot.dialog.is_some();
        if let Some(id) = snapshot.id.as_deref().filter(|s| !s.is_empty()) {
            let id_candidates: Vec<&AxElement> = refreshed
                .elements
                .iter()
                .filter(|e| {
                    e.enabled
                        && !e.is_secure_field()
                        && e.role == snapshot.role
                        && e.id.as_deref() == Some(id)
                })
                .collect();
            if !id_candidates.is_empty() {
                let picked = if has_ctx {
                    let ctx_hits: Vec<&AxElement> = id_candidates
                        .iter()
                        .copied()
                        .filter(|e| e.ancestor == snapshot.ancestor && e.dialog == snapshot.dialog)
                        .collect();
                    if ctx_hits.len() == 1 {
                        ctx_hits.first().copied()
                    } else {
                        return Err(GroundingError::NotFound);
                    }
                } else {
                    id_candidates.first().copied()
                };
                if let Some(el) = picked {
                    return Ok(GroundedTarget {
                        point: refreshed.global_to_shot(el.frame.center()),
                        element_n: Some(el.n),
                        tier: GroundingTier::AxSemantic,
                        confidence: 0.95,
                    });
                }
            }
        }
        if let Some(name) = snapshot.display_name() {
            // Prefer exact role + display_name + matching ancestor/dialog when duplicate controls exist.
            // Fail closed instead of picking a different row's button when context mismatches or is ambiguous.
            let exact_candidates: Vec<&AxElement> = refreshed
                .elements
                .iter()
                .filter(|e| {
                    e.enabled
                        && !e.is_secure_field()
                        && e.role == snapshot.role
                        && e.display_name() == Some(name)
                })
                .collect();
            if !exact_candidates.is_empty() {
                let picked = if has_ctx {
                    let ctx_hits: Vec<&AxElement> = exact_candidates
                        .iter()
                        .copied()
                        .filter(|e| e.ancestor == snapshot.ancestor && e.dialog == snapshot.dialog)
                        .collect();
                    if ctx_hits.len() == 1 {
                        ctx_hits.first().copied()
                    } else {
                        return Err(GroundingError::NotFound);
                    }
                } else {
                    exact_candidates.first().copied()
                };
                if let Some(el) = picked {
                    return Ok(GroundedTarget {
                        point: refreshed.global_to_shot(el.frame.center()),
                        element_n: Some(el.n),
                        tier: GroundingTier::AxSemantic,
                        confidence: 0.9,
                    });
                }
            }
            if !has_ctx
                && let Some(el) = match_ax(&refreshed.elements, name)
                && el.role == snapshot.role
            {
                return Ok(GroundedTarget {
                    point: refreshed.global_to_shot(el.frame.center()),
                    element_n: Some(el.n),
                    tier: GroundingTier::AxSemantic,
                    confidence: 0.85,
                });
            }
        }
        Err(GroundingError::NotFound)
    }

    /// Maps a screenshot pixel coordinate to global points, rejects hits inside any secure
    /// field, and returns the smallest-area enabled AX element containing the point (or Tier 3).
    pub fn resolve_point(
        table: &ElementTable,
        shot_pt: Point,
    ) -> Result<GroundedTarget, GroundingError> {
        if !shot_pt.x.is_finite() || !shot_pt.y.is_finite() {
            return Err(GroundingError::OutOfBounds);
        }
        if table.width > 0
            && table.height > 0
            && (shot_pt.x < 0.0
                || shot_pt.y < 0.0
                || shot_pt.x >= table.width as f64
                || shot_pt.y >= table.height as f64)
        {
            return Err(GroundingError::OutOfBounds);
        }
        let global_pt = table.shot_to_global(shot_pt);
        if table.elements.iter().any(|el| el.is_secure_field() && el.frame.contains(global_pt)) {
            return Err(GroundingError::SecureField);
        }
        let hit = table
            .elements
            .iter()
            .filter(|el| el.enabled && !el.is_secure_field() && el.frame.contains(global_pt))
            .min_by(|a, b| {
                a.frame.area().partial_cmp(&b.frame.area()).unwrap_or(std::cmp::Ordering::Equal)
            });
        if let Some(el) = hit {
            Ok(GroundedTarget {
                point: shot_pt,
                element_n: Some(el.n),
                tier: GroundingTier::AxExact,
                confidence: 1.0,
            })
        } else {
            Ok(GroundedTarget {
                point: shot_pt,
                element_n: None,
                tier: GroundingTier::VisualFallback,
                confidence: 0.6,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::{AxLayer, Rect};

    fn el(n: u32, title: &str, y: f64, layer: Option<AxLayer>) -> AxElement {
        AxElement {
            n,
            role: "AXButton".into(),
            title: Some(title.into()),
            label: None,
            placeholder: None,
            id: None,
            value: None,
            help: None,
            ancestor: None,
            dialog: None,
            frame: Rect::new(10.0, y, 80.0, 24.0),
            enabled: true,
            layer,
        }
    }

    #[test]
    fn prefers_transient_layer_and_detects_staleness() {
        let store = ElementTableStore::new();
        let a = el(1, "Save", 50.0, None);
        let b = el(2, "Save", 120.0, Some(AxLayer::Dialog));
        store.push(ElementTable {
            id: "e1".into(),
            frame_seq: 1,
            width: 1280,
            height: 800,
            display: None,
            elements: vec![a.clone(), b.clone()],
        });
        let latest = store.latest().unwrap();
        let matched = match_ax(&latest.elements, "save").unwrap();
        assert_eq!(matched.n, 2);
        let mut moved = a.clone();
        moved.frame.x += 5.0;
        assert!(is_stale(&a, &moved));
        assert!(!is_stale(&a, &a));
    }

    #[test]
    fn resolver_handles_three_tiers_secure_fields_retina_and_recovery() {
        let mut pw = el(3, "Password", 200.0, None);
        pw.role = "AXSecureTextField".into();
        pw.frame = Rect::new(100.0, 200.0, 200.0, 32.0);

        let mut cjk = el(4, "保存", 300.0, None);
        cjk.frame = Rect::new(50.0, 300.0, 100.0, 40.0);

        let mut submit = el(5, "Submit", 100.0, None);
        submit.id = Some("btn-submit".into());
        submit.frame = Rect::new(200.0, 100.0, 100.0, 40.0);

        let table = ElementTable {
            id: "e2".into(),
            frame_seq: 2,
            width: 756,
            height: 491,
            display: Some(DisplayGeometry {
                id: 1,
                width_pt: 1512.0,
                height_pt: 982.0,
                scale: 2.0,
                origin: Point::new(0.0, 0.0),
            }),
            elements: vec![pw.clone(), cjk.clone(), submit.clone()],
        };

        // Tier 1 exact element maps Retina global center (250, 120) -> shot (125, 60).
        let exact = Resolver::resolve_element(&table, 5, None).unwrap();
        assert_eq!(exact.tier, GroundingTier::AxExact);
        assert_eq!(exact.element_n, Some(5));
        assert!((exact.point.x - 125.0).abs() < 0.5);
        assert!((exact.point.y - 60.0).abs() < 0.5);

        // Tier 1 rejects secure field and stale live snapshot.
        assert_eq!(Resolver::resolve_element(&table, 3, None), Err(GroundingError::SecureField));
        let mut drifted = submit.clone();
        drifted.frame.x += 5.0;
        assert_eq!(
            Resolver::resolve_element(&table, 5, Some(&drifted)),
            Err(GroundingError::Stale)
        );

        // Tier 2 CJK semantic match.
        let zh = Resolver::resolve_semantic(&table, "保存", None).unwrap();
        assert_eq!(zh.tier, GroundingTier::AxSemantic);
        assert_eq!(zh.element_n, Some(4));

        // Fail closed on semantic or point query targeting password field (even with fallback!).
        assert_eq!(
            Resolver::resolve_semantic(&table, "Password", Some(Point::new(50.0, 50.0))),
            Err(GroundingError::SecureField)
        );
        // Point (100, 108) shot maps to (200, 216) global inside pw rect.
        assert_eq!(
            Resolver::resolve_point(&table, Point::new(100.0, 108.0)),
            Err(GroundingError::SecureField)
        );

        // Tier 3 visual fallback when AX misses and point is safe.
        let fb = Resolver::resolve_semantic(&table, "canvas knob", Some(Point::new(400.0, 300.0)))
            .unwrap();
        assert_eq!(fb.tier, GroundingTier::VisualFallback);
        assert_eq!(fb.element_n, None);

        // Stale recovery finds re-indexed element by exact id.
        let mut moved_submit = submit.clone();
        moved_submit.n = 9;
        let refreshed = ElementTable {
            id: "e3".into(),
            frame_seq: 3,
            width: 756,
            height: 491,
            display: table.display.clone(),
            elements: vec![moved_submit],
        };
        let rec = Resolver::resolve_stale_recovery(&submit, &refreshed).unwrap();
        assert_eq!(rec.tier, GroundingTier::AxSemantic);
        assert_eq!(rec.element_n, Some(9));

        // Stale recovery must reject same-id cross-role hijacking.
        let mut wrong_role = submit.clone();
        wrong_role.n = 10;
        wrong_role.role = "AXTextField".into();
        let wrong_table = ElementTable {
            id: "e4".into(),
            frame_seq: 4,
            width: 756,
            height: 491,
            display: table.display.clone(),
            elements: vec![wrong_role],
        };
        assert_eq!(
            Resolver::resolve_stale_recovery(&submit, &wrong_table),
            Err(GroundingError::NotFound)
        );

        // prompt_lines projects Retina / negative-origin global points into shot pixel space.
        let neg_table = ElementTable {
            id: "e5".into(),
            frame_seq: 5,
            width: 960,
            height: 540,
            display: Some(DisplayGeometry {
                id: 2,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale: 2.0,
                origin: Point::new(-1920.0, 0.0),
            }),
            elements: vec![el(1, "OK", 100.0, None)],
        };
        let mut ok_el = neg_table.elements[0].clone();
        ok_el.frame = Rect::new(-960.0, 540.0, 0.0, 0.0);
        let neg_table = ElementTable { elements: vec![ok_el], ..neg_table };
        let lines = neg_table.prompt_lines(CoordinateSpace::Pixel);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("@480,270"), "got: {}", lines[0]);

        // resolve_point rejects out-of-bounds coordinates.
        assert_eq!(
            Resolver::resolve_point(&table, Point::new(900.0, 10.0)),
            Err(GroundingError::OutOfBounds)
        );
    }

    #[test]
    fn ancestor_and_dialog_context_disambiguates_and_preserves_secure_isolation() {
        let mut del_a = el(1, "Delete", 40.0, None);
        del_a.ancestor = Some("Invoice A\n\"draft\" 'fake' <tag>\u{202E}\u{200B}".into());

        let mut del_b = el(2, "Delete", 90.0, None);
        del_b.ancestor = Some("Invoice B".into());

        let mut pw = el(3, "Password", 140.0, Some(AxLayer::Dialog));
        pw.role = "AXSecureTextField".into();
        pw.dialog = Some("Sign In".into());

        let mut cancel = el(4, "Cancel", 180.0, Some(AxLayer::Dialog));
        cancel.ancestor = Some("Sign In".into());
        cancel.dialog = Some("Sign In".into());

        let table = ElementTable {
            id: "ctx1".into(),
            frame_seq: 1,
            width: 800,
            height: 600,
            display: None,
            elements: vec![del_a.clone(), del_b.clone(), pw, cancel],
        };

        // Semantic matching disambiguates duplicate "Delete" buttons via ancestor context.
        let hit_b = Resolver::resolve_semantic(&table, "Delete Invoice B", None).unwrap();
        assert_eq!(hit_b.element_n, Some(2));

        // Sibling button inside a dialog with a password field is NOT falsely blocked by dialog label.
        let hit_cancel = Resolver::resolve_semantic(&table, "Cancel Sign In", None).unwrap();
        assert_eq!(hit_cancel.element_n, Some(4));

        // Targeting the password field's own label (even combined with dialog name) still fails closed.
        assert_eq!(
            Resolver::resolve_semantic(&table, "Password", None),
            Err(GroundingError::SecureField)
        );
        assert_eq!(
            Resolver::resolve_semantic(&table, "Password in Sign In", None),
            Err(GroundingError::SecureField)
        );

        // Unnamed secure field whose only label is in ancestor must fail closed (not visual fallback).
        let mut unnamed_pw = el(10, "", 220.0, None);
        unnamed_pw.title = None;
        unnamed_pw.role = "AXSecureTextField".into();
        unnamed_pw.ancestor = Some("Master Passcode".into());
        let unnamed_table = ElementTable {
            id: "u1".into(),
            frame_seq: 1,
            width: 800,
            height: 600,
            display: None,
            elements: vec![unnamed_pw],
        };
        assert_eq!(
            Resolver::resolve_semantic(
                &unnamed_table,
                "Master Passcode",
                Some(Point::new(50.0, 50.0))
            ),
            Err(GroundingError::SecureField)
        );

        // prompt_lines strips single/double quotes, angle brackets, bidi/ZWSP, and dedups ancestor == dialog.
        let lines = table.prompt_lines(CoordinateSpace::Pixel);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("in 'Invoice A draft fake tag'"), "got: {}", lines[0]);
        assert!(!lines[0].contains('\n'));
        assert!(!lines[0].contains('\u{202E}'));
        assert!(!lines[0].contains('\u{200B}'));
        assert!(!lines[0].contains('<'));
        assert!(!lines[0].contains('>'));
        assert!(lines[2].contains("dialog 'Sign In'"), "got: {}", lines[2]);
        assert!(!lines[2].contains("in 'Sign In'"), "duplicate ancestor==dialog: {}", lines[2]);
        assert!(lines.iter().all(|l| !l.contains("Password")));

        // Stale recovery picks matching ancestor when duplicate buttons exist.
        let mut del_b_moved = del_b.clone();
        del_b_moved.n = 99;
        del_b_moved.frame.y += 20.0;
        let refreshed = ElementTable {
            id: "ctx2".into(),
            frame_seq: 2,
            width: 800,
            height: 600,
            display: None,
            elements: vec![del_a.clone(), del_b_moved],
        };
        let rec = Resolver::resolve_stale_recovery(&del_b, &refreshed).unwrap();
        assert_eq!(rec.element_n, Some(99));

        // Stale recovery FAILS CLOSED when "Invoice B" disappears instead of clicking "Invoice A"'s Delete!
        let only_a = ElementTable {
            id: "ctx3".into(),
            frame_seq: 3,
            width: 800,
            height: 600,
            display: None,
            elements: vec![del_a],
        };
        assert_eq!(
            Resolver::resolve_stale_recovery(&del_b, &only_a),
            Err(GroundingError::NotFound)
        );
    }
}
