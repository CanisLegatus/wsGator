//! Offline Prometheus text exposition for a completed schema-v1 report.
//! Each sample is a gauge describing one run. Free-form fields never become labels.
use serde_json::Value;
use std::fmt::Write;

const COUNTS: &[&str] = &[
    "requested_connections",
    "attempted",
    "connected",
    "peak_active",
    "active_at_end",
    "completed",
    "cancelled_connects",
    "not_attempted",
    "messages_sent",
    "messages_received",
    "bytes_sent",
    "bytes_received",
    "pings_sent",
    "pings_received",
    "pongs_sent",
    "pongs_received",
    "pending_pings_at_stop",
    "missed_send_slots",
];

fn gauge(out: &mut String, field: &str, value: impl std::fmt::Display) {
    writeln!(out, "# TYPE wsgator_{field} gauge\nwsgator_{field} {value}").unwrap();
}

fn number(value: &Value) -> Result<f64, &'static str> {
    value
        .as_f64()
        .filter(|n| n.is_finite() && *n >= 0.0)
        .ok_or("invalid measurement")
}

pub fn to_prometheus(json: &[u8]) -> Result<String, &'static str> {
    let report: Value = serde_json::from_slice(json).map_err(|_| "invalid report JSON")?;
    if report["schema_version"].as_u64() != Some(1) {
        return Err("unsupported schema version");
    }
    let mut out = String::new();
    for &field in COUNTS {
        gauge(
            &mut out,
            field,
            report[field].as_u64().ok_or("invalid count")?,
        );
    }
    for field in [
        "load_duration_seconds",
        "elapsed_seconds",
        "send_messages_per_second",
        "receive_messages_per_second",
    ] {
        gauge(&mut out, field, number(&report[field])?);
    }
    let errors = report["errors"]
        .as_object()
        .ok_or("invalid errors")?
        .values()
        .try_fold(0u64, |sum, n| sum.checked_add(n.as_u64()?))
        .ok_or("invalid error counts")?;
    gauge(&mut out, "errors", errors);
    for field in ["handshake", "ping_rtt"] {
        let latency = &report[field];
        if latency.is_null() {
            continue;
        }
        gauge(
            &mut out,
            &format!("{field}_samples"),
            latency["samples"].as_u64().ok_or("invalid samples")?,
        );
        for stat in ["min", "mean", "p50", "p95", "p99", "max"] {
            let ms = number(&latency[format!("{stat}_ms")])?;
            gauge(&mut out, &format!("{field}_{stat}_seconds"), ms / 1000.0);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report() -> Value {
        let mut r = json!({"schema_version":1, "errors":{"ws://secret.invalid/?token=hidden":3},
            "target":"hidden", "load_duration_seconds":1,"elapsed_seconds":1,
            "send_messages_per_second":0,"receive_messages_per_second":0});
        for &field in COUNTS {
            r[field] = json!(0);
        }
        r
    }

    #[test]
    fn exposes_only_fixed_numeric_series() {
        let output = to_prometheus(report().to_string().as_bytes()).unwrap();
        assert!(output.ends_with("wsgator_errors 3\n"));
        assert!(!output.contains("hidden") && !output.contains("ws://"));
        assert!(!output.contains("ping_rtt"));
    }

    #[test]
    fn rejects_invalid_reports() {
        for (field, value) in [
            ("schema_version", json!(2)),
            ("attempted", json!(-1)),
            ("elapsed_seconds", json!("1")),
            ("errors", json!({"a":u64::MAX,"b":1})),
            ("ping_rtt", json!({})),
        ] {
            let mut r = report();
            r[field] = value;
            assert!(to_prometheus(r.to_string().as_bytes()).is_err());
        }
        assert!(to_prometheus(b"{").is_err());
    }
}
