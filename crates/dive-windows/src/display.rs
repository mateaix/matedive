//! Pure Effective DPI scaling and monitor enumeration classification helpers.

use dive_protocol::DisplayGeometry;

const BASE_WINDOWS_DPI: f64 = 96.0;

/// Converts a `GetDpiForMonitor` `HRESULT` + `dpi_x` into a validated effective scale factor.
/// Returns `None` on non-zero `HRESULT`, zero/unreasonable DPI, or non-finite values.
pub fn effective_dpi_scale(hresult: i32, dpi_x: u32) -> Option<f64> {
    if hresult != 0 || dpi_x == 0 || dpi_x > 960 {
        return None;
    }
    let scale = dpi_x as f64 / BASE_WINDOWS_DPI;
    if scale.is_finite() && scale > 0.0 { Some(scale) } else { None }
}

/// Distinct outcome for `EnumDisplayMonitors` so API failures never masquerade as 0 displays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnumerationOutcome {
    Completed,
    MonitorInfoUnreadable,
    DpiUnreadable,
    EnumerationFailed,
}

/// Classifies monitor enumeration results fail-closed.
pub fn classify_enumeration(
    enumerated_ok: bool,
    info_read_failed: bool,
    dpi_read_failed: bool,
) -> EnumerationOutcome {
    if info_read_failed {
        EnumerationOutcome::MonitorInfoUnreadable
    } else if dpi_read_failed {
        EnumerationOutcome::DpiUnreadable
    } else if !enumerated_ok {
        EnumerationOutcome::EnumerationFailed
    } else {
        EnumerationOutcome::Completed
    }
}

/// Places the primary display (origin `(0, 0)`) first while preserving deterministic ordering.
pub fn sort_displays_primary_first(displays: &mut [DisplayGeometry]) {
    displays.sort_by(|a, b| {
        let a_primary = a.origin.x == 0.0 && a.origin.y == 0.0;
        let b_primary = b.origin.x == 0.0 && b.origin.y == 0.0;
        b_primary.cmp(&a_primary).then_with(|| a.id.cmp(&b.id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dive_protocol::Point;

    #[test]
    fn effective_dpi_and_enumeration_fail_closed_cleanly() {
        assert_eq!(effective_dpi_scale(0, 96), Some(1.0));
        assert_eq!(effective_dpi_scale(0, 144), Some(1.5));
        assert_eq!(effective_dpi_scale(0, 192), Some(2.0));
        assert_eq!(effective_dpi_scale(0, 960), Some(10.0));
        assert_eq!(effective_dpi_scale(0, 961), None);
        assert_eq!(effective_dpi_scale(-1, 96), None);
        assert_eq!(effective_dpi_scale(0, 0), None);
        assert_eq!(effective_dpi_scale(0, 9999), None);

        assert_eq!(classify_enumeration(true, false, false), EnumerationOutcome::Completed);
        assert_eq!(
            classify_enumeration(false, false, false),
            EnumerationOutcome::EnumerationFailed
        );
        assert_eq!(
            classify_enumeration(false, true, false),
            EnumerationOutcome::MonitorInfoUnreadable
        );
        assert_eq!(classify_enumeration(true, false, true), EnumerationOutcome::DpiUnreadable);

        let mut list = vec![
            DisplayGeometry {
                id: 2,
                width_pt: 1920.0,
                height_pt: 1080.0,
                scale: 1.0,
                origin: Point::new(-1920.0, 0.0),
            },
            DisplayGeometry {
                id: 1,
                width_pt: 2560.0,
                height_pt: 1440.0,
                scale: 1.5,
                origin: Point::new(0.0, 0.0),
            },
        ];
        sort_displays_primary_first(&mut list);
        assert_eq!(list[0].id, 1);
        assert_eq!(list[1].id, 2);
    }
}
