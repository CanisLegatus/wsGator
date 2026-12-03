use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn incomplete_capture_returns_aggregate_failure_without_payload() {
    let capture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/examples/sample-grpc-envelopes.bin");
    let output = Command::new(env!("CARGO_BIN_EXE_wsgator"))
        .arg("grpc")
        .arg(capture)
        .args(["--json", "--expect-messages", "3"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(!stdout.contains("local example"));
    assert!(!stdout.contains("synthetic response"));
    let report: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["grpc_capture_schema_version"], 1);
    assert_eq!(report["summary"]["messages"], 2);
    assert_eq!(report["summary"]["compressed_messages"], 1);
    assert_eq!(report["summary"]["payload_bytes"], 51);
    assert_eq!(report["summary"]["issue"], "truncated_payload");
    assert_eq!(report["verdict"], "fail");
    assert_eq!(report["failures"].as_array().unwrap().len(), 2);
}

#[test]
fn complete_capture_passes_framing_but_gates_incorrect_count() {
    use std::{fs, time::SystemTime};

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "wsgator-test-grpc-{}-{nonce}.bin",
        std::process::id()
    ));
    fs::write(&path, [0, 0, 0, 0, 1, 0x80]).unwrap();
    let run = |count: &str| {
        Command::new(env!("CARGO_BIN_EXE_wsgator"))
            .arg("grpc")
            .arg(&path)
            .args(["--json", "--expect-messages", count])
            .output()
            .unwrap()
    };
    let pass = run("1");
    let fail = run("2");
    fs::remove_file(path).unwrap();
    assert_eq!(pass.status.code(), Some(0));
    assert_eq!(fail.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&pass.stdout).unwrap();
    assert_eq!(report["summary"]["issue"], Value::Null);
}
