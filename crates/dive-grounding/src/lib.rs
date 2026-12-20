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
                let name = el.display_name().unwrap_or("");
                let dis = if el.enabled { "" } else { " (disabled)" };
                let layer = el
                    .layer
                    .map(|l| format!(" (in {l:?})"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                format!("#{} {} \"{}\" @{x},{y}{dis}{layer}", el.n, el.role, name)
            })
            .collect()
    }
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

fn query_matches_element(el: &AxElement, query: &str) -> i32 {
    let q_trim = query.trim().to_lowercase();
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
    } else if !display_lower.is_empty() && display_lower.contains(&q_trim) {
        score += 15;
    }
    let tokens: Vec<&str> = q_trim
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2 || !t.is_ascii())
        .collect();
    for tok in &tokens {
        if hay.contains(tok) {
            score += 10;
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
        // Fail closed if the query matches any secure/password field in the table.
        if table
            .elements
            .iter()
            .any(|el| el.is_secure_field() && query_matches_element(el, query) > 0)
        {
            return Err(GroundingError::SecureField);
        }
        if let Some(el) = match_ax(&table.elements, query) {
            return Ok(GroundedTarget {
                point: table.global_to_shot(el.frame.center()),
                element_n: Some(el.n),
                tier: GroundingTier::AxSemantic,
                confidence: 0.9,
            });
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
        if let Some(id) = snapshot.id.as_deref().filter(|s| !s.is_empty())
            && let Some(el) = refreshed.elements.iter().find(|e| {
                e.enabled
                    && !e.is_secure_field()
                    && e.role == snapshot.role
                    && e.id.as_deref() == Some(id)
            })
        {
            return Ok(GroundedTarget {
                point: refreshed.global_to_shot(el.frame.center()),
                element_n: Some(el.n),
                tier: GroundingTier::AxSemantic,
                confidence: 0.95,
            });
        }
        if let Some(name) = snapshot.display_name() {
            if let Some(el) = refreshed.elements.iter().find(|e| {
                e.enabled
                    && !e.is_secure_field()
                    && e.role == snapshot.role
                    && e.display_name() == Some(name)
            }) {
                return Ok(GroundedTarget {
                    point: refreshed.global_to_shot(el.frame.center()),
                    element_n: Some(el.n),
                    tier: GroundingTier::AxSemantic,
                    confidence: 0.9,
                });
            }
            if let Some(el) = match_ax(&refreshed.elements, name)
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
}
