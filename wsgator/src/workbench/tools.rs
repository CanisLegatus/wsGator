use crate::{
    archive, check, contract_demo, digest, grpc_capture, html_report, junit_report, metrics_export,
    probe, recovery, sse_capture, trend,
};
use clap::Parser;
use std::{io::Cursor, path::Path};

pub(super) struct Operation {
    pub requires_probe: bool,
    pub title: &'static str,
    pub fields: &'static [&'static str],
}

pub(super) const OPERATIONS: &[Operation] = &[
    Operation {
        requires_probe: false,
        title: "Inspect report",
        fields: &["Report path", "Optional baseline path"],
    },
    Operation {
        requires_probe: false,
        title: "Browse / catalog",
        fields: &[
            "Reports directory",
            "Problems only (yes/no)",
            "Max files (default 100)",
            "Optional policy JSON",
        ],
    },
    Operation {
        requires_probe: false,
        title: "Contract lab · loopback",
        fields: &["Case (healthy/event/subscription)"],
    },
    Operation {
        requires_probe: false,
        title: "Check report thresholds",
        fields: &[
            "Report path",
            "Optional baseline path",
            "Optional policy JSON",
            "Min connected",
            "Max errors",
            "Max Ping p95 ms",
            "Max Ping p95 increase %",
        ],
    },
    Operation {
        requires_probe: false,
        title: "Metrics · Prometheus",
        fields: &["Report path"],
    },
    Operation {
        requires_probe: false,
        title: "Digest · Markdown",
        fields: &["Report path", "Optional baseline path"],
    },
    Operation {
        requires_probe: false,
        title: "Trend / regression gate",
        fields: &[
            "Baseline report",
            "Current report",
            "Additional paths (separate with |)",
            "Format (json/html/junit)",
            "Max Ping p95 increase %",
        ],
    },
    Operation {
        requires_probe: false,
        title: "Recovery analysis",
        fields: &["Observation JSON path"],
    },
    Operation {
        requires_probe: false,
        title: "SSE capture",
        fields: &[
            "Capture file",
            "Expected event count",
            "Reject truncated tail (yes/no)",
        ],
    },
    Operation {
        requires_probe: false,
        title: "gRPC capture",
        fields: &["Capture file", "Expected message count"],
    },
    Operation {
        requires_probe: true,
        title: "One-connection probe · opt-in",
        fields: &[
            "Authorized ws:// or wss:// endpoint",
            "Type AUTHORIZE for this probe",
        ],
    },
];

fn json<T: serde::Serialize>(result: &T) -> Result<String, String> {
    serde_json::to_string_pretty(result).map_err(|e| e.to_string())
}
fn read(path: &str) -> Result<Vec<u8>, String> {
    if path.is_empty() {
        return Err("File path required.".into());
    }
    check::read_local_input(Path::new(path))
}
fn yes(value: &str) -> Result<bool, String> {
    match value {
        "yes" => Ok(true),
        "no" | "" => Ok(false),
        _ => Err("Use yes or no.".into()),
    }
}
fn count(value: &str) -> Result<Option<u64>, String> {
    if value.is_empty() {
        Ok(None)
    } else {
        value
            .parse()
            .map(Some)
            .map_err(|_| "Expected a nonnegative integer.".into())
    }
}
pub(super) async fn run(
    index: usize,
    values: &[String],
    permit_probe: bool,
) -> Result<String, String> {
    let get = |i: usize| values.get(i).map_or("", |v| v.trim());
    match index {
        0 | 5 => {
            let a = read(get(0))?;
            let b = (!get(1).is_empty()).then(|| read(get(1))).transpose()?;
            digest::render_markdown(&a, b.as_deref()).map_err(str::to_string)
        }
        1 => {
            let entries = archive::list_archive(
                Path::new(get(0)),
                count(get(2))?.unwrap_or(100).min(100) as usize,
                yes(get(1))?,
            )
            .map_err(|e| e.to_string())?;
            if entries.is_empty() {
                return Ok("No matching reports.".into());
            }
            let policy = (!get(3).is_empty())
                .then(|| check::Policy::for_archive(Path::new(get(3))))
                .transpose()?;
            Ok(entries
                .iter()
                .map(|e| {
                    let gate = policy
                        .as_ref()
                        .map(|p| {
                            let failures = p.absolute_failures(
                                e.status == archive::ArchiveStatus::Interrupted,
                                e.connected,
                                e.error_count,
                                e.heartbeat_p95_ms,
                            );
                            if failures.is_empty() {
                                " · gate PASS".into()
                            } else {
                                format!(" · gate FAIL: {}", failures.join("; "))
                            }
                        })
                        .unwrap_or_default();
                    format!(
                        "{} · {} · {}/{} connected · {} errors{gate}",
                        e.file_name,
                        e.status.label(),
                        e.connected,
                        e.requested_connections,
                        e.error_count
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"))
        }
        2 => {
            use contract_demo::LabCase::*;
            let case = match get(0) {
                "" | "healthy" => Healthy,
                "event" => WrongEventId,
                "subscription" => WrongSubscriptionAck,
                _ => return Err("Select healthy, event, or subscription.".into()),
            };
            let report = contract_demo::run_lab_case(case)
                .await
                .map_err(|e| e.to_string())?;
            Ok(format!("PASS · built-in loopback only\n{report:#?}"))
        }
        3 => {
            if get(0).is_empty() {
                return Err("Report path required.".into());
            }
            let mut args = vec!["check"];
            let flags = [
                "--baseline",
                "--policy",
                "--min-connected",
                "--max-errors",
                "--max-ping-p95-ms",
                "--max-ping-p95-increase-pct",
            ];
            for (idx, flag) in flags.iter().enumerate() {
                let v = get(idx + 1);
                if !v.is_empty() {
                    args.extend([flag, v]);
                }
            }
            args.extend(["--", get(0)]);
            let options = check::Check::try_parse_from(args).map_err(|e| e.to_string())?;
            let result = options.evaluate()?;
            Ok(if result.is_empty() {
                "PASS: report meets all requested thresholds".into()
            } else {
                format!("FAIL:\n{}", result.join("\n"))
            })
        }
        4 => metrics_export::to_prometheus(&read(get(0))?).map_err(str::to_string),
        6 => {
            let mut paths = vec![get(0), get(1)];
            paths.extend(get(2).split('|').map(str::trim).filter(|s| !s.is_empty()));
            if paths.len() > 32 {
                return Err("At most 32 reports.".into());
            }
            let inputs = paths.into_iter().map(read).collect::<Result<Vec<_>, _>>()?;
            let refs = inputs.iter().map(Vec::as_slice).collect::<Vec<_>>();
            let report = trend::analyze_reports(&refs)?;
            let threshold = (!get(4).is_empty())
                .then(|| check::nonnegative(get(4)))
                .transpose()?;
            let mut failures = Vec::new();
            if let Some(t) = threshold {
                use junit_report::GateFailure::*;
                for r in &report.runs {
                    if r.status != trend::RunStatus::Complete {
                        failures.push(UncleanRun(r.index));
                    }
                    if r.ping_p95_change_pct.is_none() {
                        failures.push(IncomparableRun(r.index));
                    }
                }
                if let Some(r) = report.first_regression(t) {
                    failures.push(Regression {
                        index: r.index,
                        threshold: t,
                    });
                }
            }
            match get(3) {
                "" | "json" => json(
                    &serde_json::json!({"trend_schema_version":1,"summary":report, "verdict":if threshold.is_none() {"not_requested"} else if failures.is_empty() {"pass"} else {"fail"},"failures":failures.iter().map(ToString::to_string).collect::<Vec<_>>()}),
                ),
                "html" if threshold.is_none() => Ok(html_report::render(&report)),
                "junit" => Ok(junit_report::render(threshold.is_some(), &failures)),
                _ => Err("Use json, html (no gate), or junit.".into()),
            }
        }
        7 => {
            let bytes = read(get(0))?;
            let input = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
            let report = recovery::analyze_recovery(input).map_err(|e| format!("{e:?}"))?;
            json(&report)
        }
        8 => {
            let report = sse_capture::analyze_capture(Cursor::new(read(get(0))?))
                .map_err(|e| e.to_string())?;
            let expected = count(get(1))?;
            let complete = yes(get(2))?;
            let ok = expected.is_none_or(|n| n == report.events)
                && (!complete || !report.incomplete_block);
            json(
                &serde_json::json!({"sse_capture_schema_version":1,"verdict":if expected.is_none() && !complete {"not_requested"} else if ok {"pass"} else {"fail"}, "summary": report}),
            )
        }
        9 => {
            let report = grpc_capture::analyze_capture(Cursor::new(read(get(0))?))
                .map_err(|e| e.to_string())?;
            let ok = count(get(1))?.is_none_or(|n| n == report.messages) && report.issue.is_none();
            json(
                &serde_json::json!({"grpc_capture_schema_version":1,"verdict":if ok {"pass"} else {"fail"}, "summary":report}),
            )
        }
        10 => {
            if !permit_probe || get(1) != "AUTHORIZE" {
                return Err("Only probe a service you are authorized to check. Type AUTHORIZE for this one connection.".into());
            }
            let r = probe::probe(get(0)).await.map_err(|e| e.to_string())?;
            Ok(format!(
                "PASS · one connection\nTCP: {:.2?}\nTLS: {:.2?}\nUpgrade: {:.2?}\nHeartbeat: {:.2?}",
                r.tcp_latency, r.tls_latency, r.upgrade_latency, r.heartbeat_latency
            ))
        }
        _ => Err("Unknown operation.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ex(name: &str) -> String {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../docs/examples")
            .join(name)
            .display()
            .to_string()
    }
    #[tokio::test]
    async fn saved_reports_keep_verdict_and_format() {
        let baseline = ex("reference-report.json");
        let run_path = ex("regression-report.json");
        let check = run(
            3,
            &[run_path.clone(), baseline.clone(), ex("ci-thresholds.json")],
            false,
        )
        .await
        .unwrap();
        assert!(check.contains("FAIL") && check.contains("30.00%"));
        let trend = run(
            6,
            &[
                baseline,
                run_path,
                String::new(),
                "junit".into(),
                "20".into(),
            ],
            false,
        )
        .await
        .unwrap();
        assert!(trend.contains(r#"failures="1""#));
        let broken = run(9, &[ex("sample-grpc-envelopes.bin")], false)
            .await
            .unwrap();
        assert!(broken.contains(r#""verdict": "fail""#));
    }
    #[tokio::test]
    async fn lab_executes_in_process_and_probe_requires_consent() {
        assert!(run(2, &[], false).await.unwrap().contains("PASS"));
        assert!(
            run(
                10,
                &["wss://example.invalid".into(), "AUTHORIZE".into()],
                false
            )
            .await
            .unwrap_err()
            .contains("authorized")
        );
    }
}
