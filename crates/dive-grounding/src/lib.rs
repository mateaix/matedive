//! Accessibility element table storage (last 8 tables), transient-layer ranking,
//! 1.0pt staleness validation, and fuzzy semantic target matching.

use dive_protocol::{AxElement, CoordinateSpace};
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
    pub elements: Vec<AxElement>,
}

impl ElementTable {
    /// Formats compact prompt lines for the planner LLM (`#N role "name" @x,y`).
    pub fn prompt_lines(&self, space: CoordinateSpace) -> Vec<String> {
        self.elements
            .iter()
            .take(MAX_ELEMENTS)
            .map(|el| {
                let c = el.frame.center();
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

/// Fuzzy token/role/layer matcher for semantic `@"description"` resolution.
pub fn match_ax<'a>(elements: &'a [AxElement], query: &str) -> Option<&'a AxElement> {
    let q_lower = query.to_ascii_lowercase();
    let tokens: Vec<&str> =
        q_lower.split(|c: char| !c.is_alphanumeric()).filter(|t| t.len() >= 2).collect();
    if tokens.is_empty() {
        return None;
    }

    let mut best: Option<(i32, &AxElement)> = None;
    for el in elements {
        if !el.enabled {
            continue;
        }
        let hay = format!(
            "{} {} {} {}",
            el.role,
            el.title.as_deref().unwrap_or(""),
            el.label.as_deref().unwrap_or(""),
            el.placeholder.as_deref().unwrap_or("")
        )
        .to_ascii_lowercase();
        let mut score = 0i32;
        for tok in &tokens {
            if hay.contains(tok) {
                score += 10;
            }
        }
        if score == 0 {
            continue;
        }
        if el.layer.is_some() {
            score += 4;
        }
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, el));
        }
    }
    best.map(|(_, el)| el)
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
}
