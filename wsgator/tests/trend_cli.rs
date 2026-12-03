use serde_json::Value;
use std::{path::Path, process::Command};

fn run(ordered: &[&str], gate: Option<&str>) -> (Option<i32>, Value) {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_wsgator"));
    cmd.arg("trend").arg("--json");
    if let Some(gate) = gate {
        cmd.args(["--max-ping-p95-increase-pct", gate]);
    }
    cmd.args(ordered.iter().map(|file| directory.join(file)));
    let output = cmd.output().unwrap();
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(!text.contains("127.0.0.1"));
    assert!(!text.contains("-report.json"));
    (output.status.code(), serde_json::from_str(&text).unwrap())
}

#[test]
fn identifies_a_mid_series_regression_even_when_latest_run_recovers() {
    let inputs = [
        "reference-report.json",
        "regression-report.json",
        "trend/recovered-latency-report.json",
    ];
    let (code, report) = run(&inputs, Some("25"));
    assert_eq!(code, Some(1));
    assert_eq!(report["verdict"], "fail");
    assert_eq!(report["first_regression"], 2);
    assert_eq!(report["worst_comparable_run"], 2);
    assert_eq!(report["summary"]["runs"][2]["ping_p95_change_pct"], -2.5);
    let (code, report) = run(&inputs, Some("30"));
    assert_eq!(code, Some(0));
    assert_eq!(report["verdict"], "pass");
    assert_eq!(report["first_regression"], Value::Null);
}

#[test]
fn descriptive_trends_do_not_claim_a_gate_pass() {
    let (code, report) = run(&["reference-report.json", "regression-report.json"], None);
    assert_eq!(code, Some(0));
    assert_eq!(report["trend_schema_version"], 1);
    assert_eq!(report["verdict"], "not_requested");
    assert_eq!(report["summary"]["runs"][1]["ping_p95_change_pct"], 30.0);
}

#[test]
fn gate_fails_closed_when_recorded_settings_differ() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples/reference-report.json");
    let mut altered: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
    altered["configured_duration_seconds"] = 11.into();
    let path = std::env::temp_dir().join(format!(
        "wsgator-trend-mismatch-{}.json",
        std::process::id()
    ));
    std::fs::write(&path, serde_json::to_vec(&altered).unwrap()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .arg("trend")
        .arg(&source)
        .arg(&path)
        .args(["--json", "--max-ping-p95-increase-pct", "25"])
        .output()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        report["summary"]["runs"][1]["matches_baseline_config"],
        false
    );
    assert_eq!(
        report["summary"]["runs"][1]["ping_p95_change_pct"],
        Value::Null
    );
    assert_eq!(
        report["failures"][0],
        "run 2 cannot be compared to baseline"
    );
}

#[test]
fn html_export_is_standalone_and_only_contains_aggregate_data() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples");
    let source = directory.join("reference-report.json");
    let regression = directory.join("regression-report.json");
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_wsgator"))
            .args(["trend", "--html"])
            .arg(&source)
            .arg(&regression)
            .args(extra)
            .output()
            .unwrap()
    };
    let output = run(&[]);
    assert!(output.status.success());
    let html = String::from_utf8(output.stdout).unwrap();
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("Content-Security-Policy"));
    assert!(html.contains("1 (baseline)"));
    assert!(html.contains("+30.00%"));
    for private in [
        "127.0.0.1",
        "-report.json",
        "<script",
        "<link",
        "http://",
        "https://",
    ] {
        assert!(!html.contains(private), "unexpected: {private}");
    }
    assert_eq!(run(&["--json"]).status.code(), Some(2));
    assert_eq!(
        run(&["--max-ping-p95-increase-pct", "25"]).status.code(),
        Some(2)
    );
}
