use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Report {
    schema_version: u32,
    requested_connections: u32,
    connected: u32,
    interrupted: bool,
    errors: BTreeMap<String, u64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    ping_rtt: Option<Latency>,
}

#[derive(Deserialize)]
struct Latency {
    samples: u64,
    p95_ms: f64,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Behavior {
    Silent,
    PingPong,
    FloodText,
    FloodBinary,
}

// Missing comparison metadata is allowed for rendering, but prevents deltas.
// Nullable settings must be present where the v1 writer always emits them.
#[derive(Deserialize, PartialEq)]
struct Settings {
    version: String,
    target: String,
    behavior: Behavior,
    requested_connections: u32,
    connect_concurrency: u32,
    connect_timeout_seconds: f64,
    write_timeout_seconds: f64,
    close_timeout_seconds: f64,
    max_message_bytes: u32,
    configured_duration_seconds: f64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    subprotocol: Option<String>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    payload_bytes: Option<u64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    messages_per_second_per_connection: Option<u32>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    ping_interval_seconds: Option<f64>,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pong_timeout_seconds: Option<f64>,
    load_profile: Option<String>,
}

impl Report {
    fn read(bytes: &[u8], invalid: &'static str) -> Result<Self, &'static str> {
        let report: Self = serde_json::from_slice(bytes).map_err(|_| invalid)?;
        if report.schema_version != 1
            || report.requested_connections == 0
            || report.connected > report.requested_connections
            || report
                .ping_rtt
                .as_ref()
                .is_some_and(|latency| !latency.p95_ms.is_finite() || latency.p95_ms < 0.0)
        {
            return Err(invalid);
        }
        Ok(report)
    }

    fn error_count(&self) -> u128 {
        self.errors.values().copied().map(u128::from).sum()
    }

    fn heartbeat(&self) -> Option<&Latency> {
        self.ping_rtt.as_ref().filter(|latency| latency.samples > 0)
    }
}

/// Renders a Job Summary from saved schema-v1 JSON. Errors are safe to display.
/// Deltas are current minus baseline and depend on the settings recorded in JSON.
pub fn render_markdown(current: &[u8], baseline: Option<&[u8]>) -> Result<String, &'static str> {
    let report = Report::read(current, "Invalid current wsGator schema-v1 report")?;
    let errors = report.error_count();
    let status = if report.interrupted {
        "Interrupted"
    } else if errors > 0 {
        "Completed with errors"
    } else if report.connected < report.requested_connections {
        "Incomplete"
    } else {
        "Completed"
    };
    let heartbeat = report.heartbeat().map_or_else(
        || "Unavailable".to_owned(),
        |latency| format!("{:.3} ms ({} samples)", latency.p95_ms, latency.samples),
    );
    let mut markdown = format!(
        "## wsGator summary\n\n\
         **Result:** {status}\n\n\
         | Metric | Current |\n\
         | --- | ---: |\n\
         | Successful connections | {} / {} |\n\
         | Recorded errors | {errors} |\n\
         | Heartbeat p95 | {heartbeat} |\n",
        report.connected, report.requested_connections,
    );

    if let Some(baseline) = baseline {
        let previous = Report::read(baseline, "Invalid baseline wsGator schema-v1 report")?;
        if report.interrupted || previous.interrupted {
            markdown.push_str("\nBaseline deltas unavailable because a run was interrupted.\n");
        } else if matches!(
            (
                serde_json::from_slice::<Settings>(current),
                serde_json::from_slice::<Settings>(baseline),
            ),
            (Ok(current), Ok(previous)) if current == previous
        ) {
            let connections = i64::from(report.connected) - i64::from(previous.connected);
            let previous_errors = previous.error_count();
            let sign = if errors < previous_errors { '-' } else { '+' };
            let error_delta = errors.abs_diff(previous_errors);
            let heartbeat_delta = match (report.heartbeat(), previous.heartbeat()) {
                (Some(current), Some(previous)) => {
                    format!("{:+.3} ms", current.p95_ms - previous.p95_ms)
                }
                _ => "Unavailable".to_owned(),
            };
            markdown.push_str(&format!(
                "\n### Change from baseline\n\n\
                 Recorded settings match. Run conditions beyond those settings are unverified.\n\n\
                 | Metric | Current minus baseline |\n\
                 | --- | ---: |\n\
                 | Successful connections | {connections:+} |\n\
                 | Recorded errors | {sign}{error_delta} |\n\
                 | Heartbeat p95 | {heartbeat_delta} |\n",
            ));
        } else {
            markdown.push_str("\nBaseline deltas unavailable because the reports lack matching recorded settings.\n");
        }
    }

    Ok(markdown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn report() -> Value {
        json!({
            "schema_version": 1,
            "version": "0.4.0",
            "target": "wss://private.invalid/path-secret?token=private-token",
            "behavior": "ping-pong",
            "requested_connections": 12,
            "connected": 12,
            "interrupted": false,
            "errors": {},
            "ping_rtt": {"samples": 24, "p95_ms": 2.75, "p99_ms": 3.5},
            "connect_concurrency": 4,
            "connect_timeout_seconds": 5,
            "write_timeout_seconds": 2,
            "close_timeout_seconds": 1,
            "max_message_bytes": 1_048_576,
            "configured_duration_seconds": 10,
            "subprotocol": "private-subprotocol",
            "payload_bytes": null,
            "messages_per_second_per_connection": null,
            "ping_interval_seconds": 1,
            "pong_timeout_seconds": 2,
        })
    }

    fn render(current: &Value, baseline: Option<&Value>) -> String {
        let current = serde_json::to_vec(current).unwrap();
        let baseline = baseline.map(|report| serde_json::to_vec(report).unwrap());
        render_markdown(&current, baseline.as_deref()).unwrap()
    }

    #[test]
    fn renders_metrics_and_only_fixed_labels() {
        let mut current = report();
        current["connected"] = json!(10);
        current["errors"] = json!({"private-error\n## injected": 2, "connect_io": 3});
        current["user_label"] = json!("private-label");
        current["load_profile"] = json!("private-profile");
        let markdown = render(&current, None);

        assert_eq!(
            markdown,
            "## wsGator summary\n\n\
             **Result:** Completed with errors\n\n\
             | Metric | Current |\n\
             | --- | ---: |\n\
             | Successful connections | 10 / 12 |\n\
             | Recorded errors | 5 |\n\
             | Heartbeat p95 | 2.750 ms (24 samples) |\n"
        );
    }

    #[test]
    fn shows_signed_deltas_when_recorded_settings_match() {
        let current = report();
        let mut baseline = current.clone();
        baseline["connected"] = json!(10);
        baseline["errors"] = json!({"private-error": 3});
        baseline["ping_rtt"]["p95_ms"] = json!(3.25);
        let markdown = render(&current, Some(&baseline));

        assert!(markdown.contains("**Result:** Completed"));
        assert!(markdown.contains("| Successful connections | +2 |"));
        assert!(markdown.contains("| Recorded errors | -3 |"));
        assert!(markdown.contains("| Heartbeat p95 | -0.500 ms |"));
        assert!(!markdown.contains("private-"));
    }

    #[test]
    fn suppresses_deltas_with_different_or_missing_settings() {
        let current = report();
        for (field, value) in [
            ("target", json!("wss://another.invalid/")),
            ("load_profile", json!("ramp:2s")),
            ("ping_interval_seconds", json!(0.5)),
        ] {
            let mut baseline = current.clone();
            baseline[field] = value;
            assert!(render(&current, Some(&baseline)).contains("Baseline deltas unavailable"));
        }

        let mut baseline = current.clone();
        baseline.as_object_mut().unwrap().remove("payload_bytes");
        assert!(render(&current, Some(&baseline)).contains("Baseline deltas unavailable"));
    }

    #[test]
    fn marks_interruptions_and_unmeasured_heartbeat() {
        let mut current = report();
        current["connected"] = json!(0);
        current["ping_rtt"] = Value::Null;
        let mut baseline = report();
        baseline["ping_rtt"]["samples"] = json!(0);
        let markdown = render(&current, Some(&baseline));
        assert!(markdown.contains("**Result:** Incomplete"));
        assert_eq!(
            markdown.matches("| Heartbeat p95 | Unavailable |").count(),
            2
        );

        current["interrupted"] = json!(true);
        let markdown = render(&current, Some(&baseline));
        assert!(markdown.contains("**Result:** Interrupted"));
        assert!(markdown.contains("Baseline deltas unavailable because a run was interrupted."));
    }

    #[test]
    fn handles_large_error_counts_without_overflow() {
        let mut current = report();
        current["errors"] = json!({"first": u64::MAX, "second": u64::MAX});
        let markdown = render(&current, Some(&report()));
        assert!(markdown.contains("| Recorded errors | 36893488147419103230 |"));
        assert!(markdown.contains("| Recorded errors | +36893488147419103230 |"));
    }

    #[test]
    fn returns_fixed_errors_for_bad_inputs() {
        let invalid = "Invalid current wsGator schema-v1 report";
        assert_eq!(
            render_markdown(b"private invalid content", None),
            Err(invalid)
        );

        let mut current = report();
        current["schema_version"] = json!(2);
        let bytes = serde_json::to_vec(&current).unwrap();
        assert_eq!(render_markdown(&bytes, None), Err(invalid));
        assert_eq!(
            render_markdown(&serde_json::to_vec(&report()).unwrap(), Some(&bytes)),
            Err("Invalid baseline wsGator schema-v1 report")
        );

        current["schema_version"] = json!(1);
        current["ping_rtt"]["p95_ms"] = json!(-1);
        let bytes = serde_json::to_vec(&current).unwrap();
        assert_eq!(render_markdown(&bytes, None), Err(invalid));
    }
}
