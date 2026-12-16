use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize)]
pub struct TrendReport {
    pub runs: Vec<RunSummary>,
}

#[derive(Debug, Serialize)]
pub struct RunSummary {
    pub index: usize,
    pub status: RunStatus,
    pub requested_connections: u32,
    pub attempted: u64,
    pub connected: u64,
    pub error_count: u64,
    pub ping_p95_ms: Option<f64>,
    pub matches_baseline_config: bool,
    /// Change from run 1. Absent for interrupted runs or without a usable comparison.
    pub ping_p95_change_pct: Option<f64>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Complete,
    Incomplete,
    Errors,
    Interrupted,
}

impl TrendReport {
    /// Highest comparable Ping RTT p95 after the baseline. Ties favor the earliest run.
    pub fn worst_comparable_run(&self) -> Option<&RunSummary> {
        self.runs
            .iter()
            .skip(1)
            .rev()
            .filter_map(|run| {
                run.ping_p95_change_pct?;
                Some((run.ping_p95_ms?, run))
            })
            .max_by(|(left, _), (right, _)| left.total_cmp(right))
            .map(|(_, run)| run)
    }

    /// First comparable run strictly above the caller's percent threshold.
    pub fn first_regression(&self, threshold_pct: f64) -> Option<&RunSummary> {
        self.runs.iter().skip(1).find(|run| {
            run.ping_p95_change_pct
                .is_some_and(|change| change > threshold_pct)
        })
    }
}

#[derive(Deserialize)]
struct SavedReport {
    schema_version: u32,
    interrupted: bool,
    attempted: u64,
    connected: u64,
    #[serde(default)]
    missed_send_slots: u64,
    errors: BTreeMap<String, u64>,
    ping_rtt: Option<Latency>,
    #[serde(flatten)]
    settings: Settings,
}

// Strings here are used only for equality and never serialized or echoed in errors.
#[derive(Deserialize, PartialEq)]
struct Settings {
    target: String,
    behavior: String,
    requested_connections: u32,
    connect_concurrency: u32,
    connect_timeout_seconds: f64,
    write_timeout_seconds: f64,
    close_timeout_seconds: f64,
    max_message_bytes: u32,
    subprotocol: Option<String>,
    configured_duration_seconds: f64,
    payload_bytes: Option<u64>,
    messages_per_second_per_connection: Option<u32>,
    ping_interval_seconds: Option<f64>,
    pong_timeout_seconds: Option<f64>,
    load_profile: Option<String>,
}

#[derive(Deserialize)]
struct Latency {
    samples: u64,
    p95_ms: Option<f64>,
}

impl SavedReport {
    fn decode(bytes: &[u8], index: usize) -> Result<Self, String> {
        let mut report: Self = serde_json::from_slice(bytes)
            .map_err(|_| format!("run {index}: invalid report JSON or fields"))?;
        if report.schema_version != 1 {
            return Err(format!("run {index}: expected report schema_version 1"));
        }
        if report.attempted > u64::from(report.settings.requested_connections)
            || report.connected > report.attempted
            || report.ping_p95().is_some_and(|p95| p95 < 0.0)
        {
            return Err(format!("run {index}: invalid report metrics"));
        }
        let mut url = url::Url::parse(&report.settings.target)
            .map_err(|_| format!("run {index}: invalid endpoint"))?;
        url.set_query(None);
        url.set_fragment(None);
        let _ = url.set_username("");
        let _ = url.set_password(None);
        report.settings.target = url.to_string();
        Ok(report)
    }

    fn ping_p95(&self) -> Option<f64> {
        self.ping_rtt
            .as_ref()
            .filter(|latency| latency.samples > 0)
            .and_then(|latency| latency.p95_ms)
    }

    fn summarize(&self, baseline: &Self, index: usize) -> RunSummary {
        let settings = &self.settings;
        let error_count = self.errors.values().copied().fold(0, u64::saturating_add);
        let status = if self.interrupted {
            RunStatus::Interrupted
        } else if error_count > 0 {
            RunStatus::Errors
        } else if self.missed_send_slots > 0
            || self.connected < u64::from(settings.requested_connections)
        {
            RunStatus::Incomplete
        } else {
            RunStatus::Complete
        };
        let ping_p95_ms = self.ping_p95();
        let matches_baseline_config = *settings == baseline.settings;
        let ping_p95_change_pct = match (baseline.ping_p95(), ping_p95_ms) {
            (Some(first), Some(current))
                if matches_baseline_config
                    && !baseline.interrupted
                    && !self.interrupted
                    && first > 0.0 =>
            {
                let change = (current - first) / first * 100.0;
                change.is_finite().then_some(change)
            }
            _ => None,
        };
        RunSummary {
            index,
            status,
            requested_connections: settings.requested_connections,
            attempted: self.attempted,
            connected: self.connected,
            error_count,
            ping_p95_ms,
            matches_baseline_config,
            ping_p95_change_pct,
        }
    }
}

/// Compare 2 to 32 saved schema-v1 reports in the supplied order using run 1 as the baseline.
pub fn analyze_reports(reports: &[&[u8]]) -> Result<TrendReport, String> {
    if !(2..=32).contains(&reports.len()) {
        return Err("expected 2 to 32 saved reports".into());
    }
    let baseline = SavedReport::decode(reports[0], 1)?;
    let mut runs = Vec::with_capacity(reports.len());
    runs.push(baseline.summarize(&baseline, 1));
    for (offset, bytes) in reports[1..].iter().enumerate() {
        let index = offset + 2;
        runs.push(SavedReport::decode(bytes, index)?.summarize(&baseline, index));
    }
    Ok(TrendReport { runs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn report(p95_ms: f64) -> Value {
        json!({
            "schema_version": 1,
            "version": "0.12.0",
            "target": "wss://synthetic.example/private-path",
            "behavior": "ping-pong",
            "requested_connections": 10,
            "connect_concurrency": 5,
            "connect_timeout_seconds": 1,
            "write_timeout_seconds": 1,
            "close_timeout_seconds": 1,
            "max_message_bytes": 1024,
            "subprotocol": "private-subprotocol",
            "configured_duration_seconds": 10,
            "ping_interval_seconds": 0.25,
            "pong_timeout_seconds": 1,
            "load_profile": "ramp:2s",
            "interrupted": false,
            "attempted": 10,
            "connected": 10,
            "errors": {},
            "ping_rtt": { "samples": 40, "p95_ms": p95_ms }
        })
    }

    fn analyze(values: &[Value]) -> TrendReport {
        let bytes: Vec<_> = values
            .iter()
            .map(|value| serde_json::to_vec(value).unwrap())
            .collect();
        let reports: Vec<_> = bytes.iter().map(Vec::as_slice).collect();
        analyze_reports(&reports).unwrap()
    }

    #[test]
    fn keeps_input_order_and_finds_worst_and_first_above_threshold() {
        let mut second = report(10.5);
        second["version"] = json!("future-version");
        let trend = analyze(&[
            report(10.0),
            second,
            report(12.0),
            report(14.0),
            report(14.0),
            report(8.0),
        ]);
        assert_eq!(
            trend.runs.iter().map(|run| run.index).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(
            trend
                .runs
                .iter()
                .map(|run| run.ping_p95_change_pct)
                .collect::<Vec<_>>(),
            [
                Some(0.0),
                Some(5.0),
                Some(20.0),
                Some(40.0),
                Some(40.0),
                Some(-20.0)
            ]
        );
        assert_eq!(trend.worst_comparable_run().unwrap().index, 4);
        assert_eq!(trend.first_regression(5.0).unwrap().index, 3);
        assert!(trend.first_regression(40.0).is_none());
    }

    #[test]
    fn requires_samples_and_a_positive_baseline_for_percentages() {
        let mut missing = report(10.0);
        missing.as_object_mut().unwrap().remove("ping_rtt");
        let mut empty = report(99.0);
        empty["ping_rtt"]["samples"] = json!(0);
        let mut no_p95 = report(99.0);
        no_p95["ping_rtt"].as_object_mut().unwrap().remove("p95_ms");
        let trend = analyze(&[report(10.0), missing.clone(), empty, no_p95, report(0.0)]);
        assert!(
            trend.runs[1..4]
                .iter()
                .all(|run| run.ping_p95_ms.is_none() && run.ping_p95_change_pct.is_none())
        );
        assert_eq!(trend.runs[4].ping_p95_ms, Some(0.0));
        assert_eq!(trend.runs[4].ping_p95_change_pct, Some(-100.0));
        for baseline in [missing, report(0.0)] {
            let trend = analyze(&[baseline, report(10.0)]);
            assert!(
                trend
                    .runs
                    .iter()
                    .all(|run| run.ping_p95_change_pct.is_none())
            );
            assert!(trend.worst_comparable_run().is_none());
        }
    }

    #[test]
    fn flags_mismatched_settings_and_excludes_interrupted_runs() {
        let mut inputs = vec![report(10.0)];
        for (field, value) in [
            ("target", json!("wss://other.example")),
            ("connect_concurrency", json!(3)),
            ("ping_interval_seconds", json!(0.5)),
            ("load_profile", Value::Null),
        ] {
            let mut mismatch = report(99.0);
            mismatch[field] = value;
            inputs.push(mismatch);
        }
        let mut interrupted = report(99.0);
        interrupted["interrupted"] = json!(true);
        inputs.push(interrupted.clone());
        let trend = analyze(&inputs);
        assert!(
            trend.runs[1..5]
                .iter()
                .all(|run| !run.matches_baseline_config && run.ping_p95_change_pct.is_none())
        );
        assert!(trend.runs[5].matches_baseline_config);
        assert_eq!(trend.runs[5].status, RunStatus::Interrupted);
        assert!(trend.runs[5].ping_p95_change_pct.is_none());
        assert!(
            analyze(&[interrupted, report(20.0)]).runs[1]
                .ping_p95_change_pct
                .is_none()
        );
    }

    #[test]
    fn exposes_counts_and_fixed_status_without_input_strings() {
        let mut failed = report(15.0);
        failed["errors"] = json!({"private-error-with-credential": 2, "/private/error-path": 3});
        failed["event"] = json!("private-event");
        let mut partial = report(20.0);
        partial["connected"] = json!(9);
        let trend = analyze(&[report(10.0), failed, partial]);
        let output = serde_json::to_value(trend).unwrap();
        assert_eq!(
            output["runs"][1],
            json!({
                "index": 2, "status": "errors", "requested_connections": 10, "attempted": 10,
                "connected": 10, "error_count": 5, "ping_p95_ms": 15.0,
                "matches_baseline_config": true, "ping_p95_change_pct": 50.0
            })
        );
        assert_eq!(output["runs"][2]["status"], "incomplete");
        let serialized = output.to_string();
        for secret in ["private", "wss://", "ramp:2s"] {
            assert!(!serialized.contains(secret));
        }
    }

    #[test]
    fn validates_count_and_returns_indexed_errors_without_source_text() {
        let bytes = serde_json::to_vec(&report(10.0)).unwrap();
        assert!(analyze_reports(&[]).is_err());
        assert!(analyze_reports(&[&bytes]).is_err());
        assert_eq!(
            analyze_reports(&[bytes.as_slice(); 32]).unwrap().runs.len(),
            32
        );
        assert!(analyze_reports(&[bytes.as_slice(); 33]).is_err());
        for bad in [
            b"{ broken private-url".as_slice(),
            br#"{"schema_version":"private-path"}"#,
        ] {
            assert_eq!(
                analyze_reports(&[&bytes, bad]).unwrap_err(),
                "run 2: invalid report JSON or fields"
            );
        }
        let mut unsupported = report(10.0);
        unsupported["schema_version"] = json!(2);
        let unsupported = serde_json::to_vec(&unsupported).unwrap();
        assert_eq!(
            analyze_reports(&[&bytes, &unsupported]).unwrap_err(),
            "run 2: expected report schema_version 1"
        );
    }
}
