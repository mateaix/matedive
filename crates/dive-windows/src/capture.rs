//! Pure Windows capture routing & deadline budget planner (`WGC` primary, `GDI` fallback).

use serde::{Deserialize, Serialize};

/// Minimum deadline reserved for the legacy GDI fallback so modern WGC timeouts never starve it.
pub const LEGACY_DEADLINE_FLOOR_MS: u64 = 200;

/// Selected Windows capture backend route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureRoute {
    /// `Windows.Graphics.Capture` (D3D11) primary with reserved fallback budget.
    ModernWgcThenGdi { modern_budget_ms: u64, fallback_floor_ms: u64 },
    /// Direct GDI fallback (either WGC unsupported or total budget <= floor).
    LegacyGdiOnly { budget_ms: u64 },
}

/// Computes the capture route and budgets ensuring legacy fallback is never starved.
pub fn plan_capture_budget(total_ms: u64, modern_supported: bool) -> CaptureRoute {
    if !modern_supported || total_ms <= LEGACY_DEADLINE_FLOOR_MS {
        return CaptureRoute::LegacyGdiOnly { budget_ms: total_ms };
    }
    CaptureRoute::ModernWgcThenGdi {
        modern_budget_ms: total_ms - LEGACY_DEADLINE_FLOOR_MS,
        fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_planner_reserves_fallback_floor_and_routes_unsupported_to_gdi() {
        assert_eq!(
            plan_capture_budget(1000, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: 800,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(plan_capture_budget(0, true), CaptureRoute::LegacyGdiOnly { budget_ms: 0 });
        assert_eq!(plan_capture_budget(199, true), CaptureRoute::LegacyGdiOnly { budget_ms: 199 });
        assert_eq!(plan_capture_budget(200, true), CaptureRoute::LegacyGdiOnly { budget_ms: 200 });
        assert_eq!(
            plan_capture_budget(201, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: 1,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(
            plan_capture_budget(u64::MAX, true),
            CaptureRoute::ModernWgcThenGdi {
                modern_budget_ms: u64::MAX - LEGACY_DEADLINE_FLOOR_MS,
                fallback_floor_ms: LEGACY_DEADLINE_FLOOR_MS,
            }
        );
        assert_eq!(plan_capture_budget(50, true), CaptureRoute::LegacyGdiOnly { budget_ms: 50 });
        assert_eq!(
            plan_capture_budget(1500, false),
            CaptureRoute::LegacyGdiOnly { budget_ms: 1500 }
        );
    }
}
