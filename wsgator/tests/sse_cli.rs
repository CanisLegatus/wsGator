use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn sse_capture_is_offline_and_omits_raw_contents() {
    let capture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples/sample-event-stream.sse");
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .arg("sse")
        .arg(capture)
        .arg("--json")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    for secret in [
        "local-example-001",
        "sample-update",
        "demo line one",
        "sample content",
    ] {
        assert!(!stdout.contains(secret));
    }
    let report: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["sse_capture_schema_version"], 1);
    let summary = &report["summary"];
    assert_eq!(summary["events"], 2);
    assert_eq!(summary["default_events"], 1);
    assert_eq!(summary["named_events"], 1);
    assert_eq!(summary["comments"], 1);
    assert_eq!(summary["valid_retry_directives"], 1);
    assert_eq!(summary["incomplete_block"], true);
}

#[test]
fn sse_optional_checks_gate_event_count_and_truncation() {
    let capture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples/sample-event-stream.sse");
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
            .arg("sse")
            .arg(&capture)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        (
            output.status.code(),
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        )
    };
    let (code, result) = run(&["--expect-events", "2"]);
    assert_eq!(code, Some(0));
    assert_eq!(result["verdict"], "pass");
    let (code, result) = run(&["--expect-events", "3", "--require-complete"]);
    assert_eq!(code, Some(1));
    assert_eq!(result["verdict"], "fail");
    assert_eq!(result["failures"].as_array().unwrap().len(), 2);
}
