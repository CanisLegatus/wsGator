use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture(PathBuf);
impl Fixture {
    fn new(report: &Value) -> Self {
        let path = std::env::temp_dir().join(format!(
            "wsgator-check-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::write(&path, serde_json::to_vec(report).unwrap()).unwrap();
        Self(path)
    }

    fn check(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_wsgator"))
            .arg("check")
            .arg(&self.0)
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn report(p95: f64) -> Value {
    json!({
        "schema_version": 1,
        "behavior": "ping-pong",
        "requested_connections": 1,
        "connected": 1,
        "errors": {},
        "interrupted": false,
        "configured_duration_seconds": 1.0,
        "ping_interval_seconds": 0.2,
        "pong_timeout_seconds": 0.5,
        "ping_rtt": { "samples": 5, "p95_ms": p95 },
        "target": "ws://localhost/?test=not-for-output",
        "connect_concurrency": 1,
        "connect_timeout_seconds": 1.0,
        "write_timeout_seconds": 1.0,
        "close_timeout_seconds": 1.0,
        "max_message_bytes": 1024,
    })
}

fn code(out: &Output, expected: i32) {
    assert_eq!(
        out.status.code(),
        Some(expected),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn accepts_all_thresholds_including_equality() {
    let out = Fixture::new(&report(10.0)).check(&[
        "--min-connected",
        "1",
        "--max-errors",
        "0",
        "--max-ping-p95-ms",
        "10",
    ]);
    code(&out, 0);
    assert!(String::from_utf8_lossy(&out.stdout).contains("PASS"));
}

#[test]
fn reports_each_failed_threshold_without_printing_target() {
    let mut r = report(15.0);
    r["connected"] = json!(0);
    r["errors"] = json!({"test": 2});
    let out = Fixture::new(&r).check(&[
        "--min-connected",
        "1",
        "--max-errors",
        "0",
        "--max-ping-p95-ms",
        "10",
    ]);
    code(&out, 1);
    let diagnostics = String::from_utf8_lossy(&out.stderr);
    for marker in ["connected 0", "errors 2", "Ping p95 15.000"] {
        assert!(diagnostics.contains(marker), "{diagnostics}");
    }
    assert!(!diagnostics.contains("not-for-output"));
}

#[test]
fn rejects_missing_latency_and_interrupted_runs() {
    let mut r = report(10.0);
    r["ping_rtt"] = Value::Null;
    r["interrupted"] = json!(true);
    let out = Fixture::new(&r).check(&["--max-ping-p95-ms", "50"]);
    code(&out, 1);
    let diagnostics = String::from_utf8_lossy(&out.stderr);
    assert!(diagnostics.contains("interrupted") && diagnostics.contains("no samples"));
}

#[test]
fn gates_regression_independently_of_absolute_p95() {
    let baseline = Fixture::new(&report(10.0));
    let current = Fixture::new(&report(12.5));
    let args = [
        "--baseline",
        baseline.0.to_str().unwrap(),
        "--max-ping-p95-increase-pct",
    ];
    let result = current.check(&[args[0], args[1], args[2], "20", "--max-ping-p95-ms", "15"]);
    code(&result, 1);
    assert!(String::from_utf8_lossy(&result.stderr).contains("+25.00%"));
    code(&current.check(&[args[0], args[1], args[2], "25"]), 0);
}

#[test]
fn rejects_invalid_input_and_incomparable_baseline() {
    let current = Fixture::new(&report(8.0));
    code(&current.check(&[]), 2);
    code(&current.check(&["--max-ping-p95-ms", "NaN"]), 2);
    let mut invalid = report(10.0);
    invalid["schema_version"] = json!(2);
    code(&Fixture::new(&invalid).check(&["--max-errors", "0"]), 2);
    invalid["schema_version"] = json!(1);
    invalid["ping_interval_seconds"] = json!(0.9);
    let baseline = Fixture::new(&invalid);
    code(
        &current.check(&[
            "--baseline",
            baseline.0.to_str().unwrap(),
            "--max-ping-p95-increase-pct",
            "20",
        ]),
        2,
    );
}

#[test]
fn accepts_versionable_policy_and_rejects_bad_or_conflicting_policy() {
    let run = Fixture::new(&report(10.0));
    let good = Fixture::new(&json!({"max_errors": 0, "max_ping_p95_ms": 10.0}));
    let policy = good.0.to_str().unwrap();
    code(&run.check(&["--policy", policy]), 0);
    code(&run.check(&["--policy", policy, "--max-errors", "0"]), 2);
    let bogus = Fixture::new(&json!({"max_erors": 0}));
    code(&run.check(&["--policy", bogus.0.to_str().unwrap()]), 2);
    let empty = Fixture::new(&json!({}));
    code(&run.check(&["--policy", empty.0.to_str().unwrap()]), 2);
    let regression = Fixture::new(&json!({"max_ping_p95_increase_pct": 5}));
    let old = Fixture::new(&report(8.0));
    code(
        &run.check(&[
            "--policy",
            regression.0.to_str().unwrap(),
            "--baseline",
            old.0.to_str().unwrap(),
        ]),
        1,
    );
}

#[test]
fn rejects_bad_fields_without_echoing_report_contents() {
    let mut invalid = report(10.0);
    invalid["connected"] = json!("sensitive-from-malformed-report");
    let out = Fixture::new(&invalid).check(&["--max-errors", "0"]);
    code(&out, 2);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("sensitive-from-malformed-report"));
}

#[test]
fn distinguishes_missed_load_from_zero_recorded_errors() {
    let mut run = report(10.0);
    run["behavior"] = json!("flood-text");
    run["missed_send_slots"] = json!(4u64);
    let out = Fixture::new(&run).check(&["--max-errors", "0"]);
    code(&out, 1);
    assert!(String::from_utf8_lossy(&out.stderr).contains("4 missed send slots"));
}

#[test]
fn regression_baseline_cannot_compare_different_endpoints_or_write_timeouts() {
    let mut run = report(10.0);
    run["write_timeout_seconds"] = json!(5.0);
    let current = Fixture::new(&run);
    for (field, value) in [
        ("target", json!("ws://localhost/nonmatching-path")),
        ("write_timeout_seconds", json!(1.0)),
    ] {
        let mut baseline = run.clone();
        baseline[field] = value;
        let baseline = Fixture::new(&baseline);
        code(
            &current.check(&[
                "--baseline",
                baseline.0.to_str().unwrap(),
                "--max-ping-p95-increase-pct",
                "20",
            ]),
            2,
        );
    }
}
