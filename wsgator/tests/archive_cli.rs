use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn catalogue_can_be_consumed_as_local_json() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples");
    let run = |extra: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
            .arg("catalog")
            .arg(&directory)
            .arg("--json")
            .args(extra)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(!String::from_utf8_lossy(&output.stdout).contains("ws://"));
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let result = run(&[]);
    assert_eq!(result["archive_schema_version"], 1);
    let reports = result["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0]["display_name"], "reference-report.json");
    assert_eq!(reports[0]["recorded_errors"], "0");
    assert_eq!(reports[1]["heartbeat_p95_ms"], 52.0);
    assert!(reports[0].get("source_path").is_none());
    assert_eq!(run(&["--problems"])["reports"], serde_json::json!([]));
}

#[test]
fn catalogue_can_find_finished_runs_that_failed_a_policy() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples");
    let policy = directory.join("archive-thresholds.json");
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .arg("catalog")
        .arg(&directory)
        .arg("--json")
        .arg("--problems")
        .arg("--policy")
        .arg(policy)
        .output()
        .unwrap();
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let reports = result["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["display_name"], "regression-report.json");
    assert_eq!(reports[0]["status"], "OK");
    assert_eq!(reports[0]["policy_verdict"], "fail");
    assert!(
        reports[0]["policy_failures"][0]
            .as_str()
            .unwrap()
            .contains("maximum 45.000 ms")
    );
}

#[test]
fn archive_rejects_a_relative_policy_without_a_comparable_pair() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples");
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .arg("catalog")
        .arg(&directory)
        .arg("--policy")
        .arg(directory.join("ci-thresholds.json"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("absolute thresholds"));
}
