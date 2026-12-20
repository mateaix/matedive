//! Pure Windows UIPI (User Interface Privilege Isolation) mandatory-label RID gate.
//!
//! `SendInput` from a lower-integrity process (e.g. Medium) to a higher-integrity window
//! (e.g. High / Elevated Admin) is silently dropped by Windows without returning an error.
//! Comparing token integrity RIDs catches that boundary upfront and fails closed.

use serde::{Deserialize, Serialize};

pub const SECURITY_MANDATORY_LOW_RID: u32 = 0x1000;
pub const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
pub const SECURITY_MANDATORY_HIGH_RID: u32 = 0x3000;
pub const SECURITY_MANDATORY_SYSTEM_RID: u32 = 0x4000;

/// Non-blocking outcome of a UIPI integrity check (`Err` is returned when strictly blocked).
/// Callers must match explicitly rather than assuming `Ok(_)` proves same-integrity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityDecision {
    /// Both integrity levels are readable and `target_rid <= caller_rid`.
    Permitted,
    /// One or both RIDs could not be read; caller must NOT assert same-integrity.
    UnknownBestEffort,
}

/// Returns `true` iff `target_rid` is at or below `caller_rid`.
pub fn integrity_permits_input(caller_rid: u32, target_rid: u32) -> bool {
    target_rid <= caller_rid
}

/// Pure UIPI gate classifier returning `Err` only when `target_rid > caller_rid` is proven.
pub fn evaluate_integrity_gate(
    caller_rid: Option<u32>,
    target_rid: Option<u32>,
) -> Result<IntegrityDecision, String> {
    match (caller_rid, target_rid) {
        (Some(caller), Some(target)) if !integrity_permits_input(caller, target) => Err(format!(
            "UIPI blocks input across integrity boundary (caller=0x{caller:04x}, target=0x{target:04x})"
        )),
        (Some(_), Some(_)) => Ok(IntegrityDecision::Permitted),
        _ => Ok(IntegrityDecision::UnknownBestEffort),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uipi_gate_permits_same_or_lower_blocks_higher_and_marks_unreadable_unknown() {
        assert!(integrity_permits_input(SECURITY_MANDATORY_MEDIUM_RID, SECURITY_MANDATORY_LOW_RID));
        assert!(integrity_permits_input(
            SECURITY_MANDATORY_MEDIUM_RID,
            SECURITY_MANDATORY_MEDIUM_RID
        ));
        assert!(!integrity_permits_input(
            SECURITY_MANDATORY_MEDIUM_RID,
            SECURITY_MANDATORY_HIGH_RID
        ));

        assert_eq!(
            evaluate_integrity_gate(
                Some(SECURITY_MANDATORY_HIGH_RID),
                Some(SECURITY_MANDATORY_MEDIUM_RID)
            ),
            Ok(IntegrityDecision::Permitted)
        );
        let denied = evaluate_integrity_gate(
            Some(SECURITY_MANDATORY_MEDIUM_RID),
            Some(SECURITY_MANDATORY_HIGH_RID),
        )
        .unwrap_err();
        assert!(denied.contains("UIPI"));
        assert!(denied.contains("0x2000") && denied.contains("0x3000"));

        // Unreadable tokens never falsely claim Permitted.
        assert_eq!(
            evaluate_integrity_gate(Some(SECURITY_MANDATORY_MEDIUM_RID), None),
            Ok(IntegrityDecision::UnknownBestEffort)
        );
        assert_eq!(
            evaluate_integrity_gate(None, Some(SECURITY_MANDATORY_SYSTEM_RID)),
            Ok(IntegrityDecision::UnknownBestEffort)
        );
    }
}
