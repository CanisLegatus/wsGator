//! Detects sustained recovery in a pre-collected series of complete windows.
//!
//! Input JSON Schema (the analyzer also checks order, alignment and arithmetic
//! overflow, and requires counts and times to fit in `u64`):
//!
//! ```json
//! {
//!   "type": "object",
//!   "additionalProperties": false,
//!   "required": ["window_ms", "max_errors", "max_latency_ms", "min_observations",
//!                "consecutive_healthy_windows", "windows"],
//!   "properties": {
//!     "window_ms": {"type": "integer", "minimum": 1},
//!     "max_errors": {"type": "integer", "minimum": 0},
//!     "max_latency_ms": {"type": "number", "minimum": 0},
//!     "min_observations": {"type": "integer", "minimum": 1},
//!     "consecutive_healthy_windows": {"type": "integer", "minimum": 1},
//!     "windows": {
//!       "type": "array",
//!       "items": {
//!         "type": "object",
//!         "additionalProperties": false,
//!         "required": ["offset_ms", "observations", "errors", "latency_ms"],
//!         "properties": {
//!           "offset_ms": {"type": "integer", "minimum": 0},
//!           "observations": {"type": "integer", "minimum": 0},
//!           "errors": {"type": "integer", "minimum": 0},
//!           "latency_ms": {"type": "number", "minimum": 0}
//!         }
//!       }
//!     }
//!   }
//! }
//! ```

use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    window_ms: u64,
    max_errors: u64,
    max_latency_ms: f64,
    min_observations: u64,
    consecutive_healthy_windows: u64,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    // Start of [offset_ms, offset_ms + window_ms), relative to the event.
    offset_ms: u64,
    observations: u64,
    errors: u64,
    latency_ms: f64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RecoveryResult {
    Recovered { confirmed_at_ms: u64 },
    NotObserved,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecoveryError {
    Json,
    Limits,
    Window,
}

/// Returns the end of the first window that completes the required healthy run.
/// Gaps reset the run, and malformed windows anywhere invalidate the fixture.
pub fn analyze_recovery(input: &str) -> Result<RecoveryResult, RecoveryError> {
    let fixture: Fixture = serde_json::from_str(input).map_err(|_| RecoveryError::Json)?;
    if fixture.window_ms == 0
        || fixture.min_observations == 0
        || fixture.consecutive_healthy_windows == 0
        || !fixture.max_latency_ms.is_finite()
        || fixture.max_latency_ms < 0.0
    {
        return Err(RecoveryError::Limits);
    }

    let mut previous_end = 0;
    let mut streak = 0;
    let mut result = RecoveryResult::NotObserved;
    for window in fixture.windows {
        let end = window
            .offset_ms
            .checked_add(fixture.window_ms)
            .ok_or(RecoveryError::Window)?;
        if window.offset_ms % fixture.window_ms != 0
            || window.offset_ms < previous_end
            || !window.latency_ms.is_finite()
            || window.latency_ms < 0.0
        {
            return Err(RecoveryError::Window);
        }

        if result == RecoveryResult::NotObserved {
            if window.offset_ms != previous_end {
                streak = 0;
            }
            if window.observations >= fixture.min_observations
                && window.errors <= fixture.max_errors
                && window.latency_ms <= fixture.max_latency_ms
            {
                streak += 1;
                if streak == fixture.consecutive_healthy_windows {
                    result = RecoveryResult::Recovered {
                        confirmed_at_ms: end,
                    };
                }
            } else {
                streak = 0;
            }
        }
        previous_end = end;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn fixture(windows: &[(u64, u64, u64, f64)]) -> Value {
        let windows: Vec<_> = windows
            .iter()
            .map(|&(offset_ms, observations, errors, latency_ms)| {
                json!({
                    "offset_ms": offset_ms, "observations": observations,
                    "errors": errors, "latency_ms": latency_ms
                })
            })
            .collect();
        json!({
            "window_ms": 1000, "max_errors": 1, "max_latency_ms": 50.0,
            "min_observations": 10, "consecutive_healthy_windows": 2, "windows": windows
        })
    }

    #[test]
    fn confirms_first_healthy_run_at_last_window_end() {
        let input = fixture(&[
            (0, 10, 2, 40.0),
            (1000, 10, 1, 50.0),
            (2000, 10, 0, 45.0),
            (3000, 11, 0, 30.0),
        ]);
        let result = analyze_recovery(&input.to_string()).unwrap();
        assert_eq!(
            serde_json::to_string(&result).unwrap(),
            r#"{"status":"recovered","confirmed_at_ms":3000}"#
        );
    }

    #[test]
    fn recovery_not_observed() {
        let input = fixture(&[
            (0, 10, 1, 50.0),
            (1000, 9, 0, 45.0),
            (2000, 10, 0, 50.1),
            (3000, 10, 1, 45.0),
        ]);
        let result = analyze_recovery(&input.to_string()).unwrap();
        assert_eq!(
            serde_json::to_string(&result).unwrap(),
            r#"{"status":"not_observed"}"#
        );
        assert_eq!(
            analyze_recovery(&fixture(&[]).to_string()),
            Ok(RecoveryResult::NotObserved)
        );
    }

    #[test]
    fn missing_window_breaks_the_run() {
        let windows = [(0, 10, 0, 25.0), (2000, 10, 0, 25.0), (3000, 10, 0, 25.0)];
        assert_eq!(
            analyze_recovery(&fixture(&windows[..2]).to_string()),
            Ok(RecoveryResult::NotObserved)
        );
        assert_eq!(
            analyze_recovery(&fixture(&windows).to_string()),
            Ok(RecoveryResult::Recovered {
                confirmed_at_ms: 4000,
            })
        );
    }

    #[test]
    fn rejects_malformed_input() {
        let mut input = fixture(&[]);
        input["window_ms"] = json!(0);
        assert_eq!(
            analyze_recovery(&input.to_string()),
            Err(RecoveryError::Limits)
        );
        input["extra"] = json!(1);
        assert_eq!(
            analyze_recovery(&input.to_string()),
            Err(RecoveryError::Json)
        );
        assert_eq!(analyze_recovery("{"), Err(RecoveryError::Json));

        let prefix = [(0, 10, 0, 25.0), (1000, 10, 0, 25.0)];
        for invalid in [
            (0, 10, 0, 25.0),
            (1000, 10, 0, 25.0),
            (2500, 10, 0, 25.0),
            (2000, 10, 0, -1.0),
            (u64::MAX, 10, 0, 25.0),
        ] {
            let input = fixture(&[prefix[0], prefix[1], invalid]);
            assert_eq!(
                analyze_recovery(&input.to_string()),
                Err(RecoveryError::Window)
            );
        }
    }
}
