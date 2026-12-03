use serde_json::Value;
use std::process::Command;

#[test]
fn lab_returns_only_fixed_loopback_metrics() {
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .args(["lab", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["lab_schema_version"], 1);
    assert_eq!(value["scope"], "built-in-loopback-only");
    assert_eq!(value["result"], "pass");
    let ack = value["subscription_ack_ms"].as_f64().unwrap();
    let event = value["expected_event_ms"].as_f64().unwrap();
    let ping = value["ping_rtt_ms"].as_f64().unwrap();
    assert!(ack >= 0.0 && ack <= event && event < 5000.0);
    assert!((0.0..5000.0).contains(&ping));
    assert!(value.get("target").is_none());
}

#[test]
fn lab_has_no_destination_parameter() {
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .args(["lab", "--url", "ws://localhost:1"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}
