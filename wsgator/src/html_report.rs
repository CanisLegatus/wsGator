use std::fmt::Write;

use crate::trend::{RunStatus, RunSummary, TrendReport};

const DOCUMENT_START: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<title>wsGator trend report</title>
<style>
  body { margin: 0; background: #f4f6fa; color: #192536; font: 1rem/1.5 system-ui, sans-serif; }
  main { max-width: 72rem; margin: auto; padding: clamp(1rem, 4vw, 3rem); }
  h1 { margin: 0 0 1rem; line-height: 1.2; }
  .table-scroll { overflow-x: auto; border: 1px solid #b9c6d6; border-radius: .5rem; }
  table { width: 100%; min-width: 42rem; border-collapse: collapse; background: #fff; }
  caption { text-align: left; padding: .75rem; }
  th, td { padding: .55rem .75rem; border-top: 1px solid #b9c6d6; text-align: left; }
  thead th { background: #dfe8f4; vertical-align: bottom; }
  tbody tr:nth-child(even) { background: #f4f6fa; }
  .number { text-align: right; font-variant-numeric: tabular-nums; }
  @media print {
    body { background: #fff; color: #000; font-size: 9pt; }
    main { padding: 0; }
    .table-scroll { overflow: visible; border: 0; }
    table { min-width: 0; }
    th, td { overflow-wrap: anywhere; padding: .25rem; }
    thead { display: table-header-group; }
    tr { break-inside: avoid; }
  }
</style>
</head>
<body>
<main>
<h1 id="report-title">wsGator trend report</h1>
"#;

/// Render a standalone HTML document from aggregate trend data.
pub fn render(report: &TrendReport) -> String {
    let mut html = String::from(DOCUMENT_START);
    if let Some(baseline) = report.runs.first() {
        html.push_str(
            r#"<div class="table-scroll" role="region" aria-labelledby="report-title" tabindex="0">
<table>
<caption>Saved runs in input order. Run 1 is the baseline.</caption>
<thead><tr>
<th scope="col">Run</th><th scope="col">Status</th>
<th scope="col" class="number">Requested</th><th scope="col" class="number">Attempted</th>
<th scope="col" class="number">Connected</th><th scope="col" class="number">Errors</th>
<th scope="col" class="number">Ping RTT p95 (ms)</th><th scope="col" class="number">p95 change vs. baseline</th>
</tr></thead>
<tbody>
"#,
        );
        let baseline_usable = !matches!(baseline.status, RunStatus::Interrupted)
            && measured_p95(baseline).is_some_and(|value| value > 0.0);
        for (offset, run) in report.runs.iter().enumerate() {
            write_row(&mut html, offset + 1, run, baseline_usable);
        }
        html.push_str("</tbody>\n</table>\n</div>\n");
    } else {
        html.push_str("<p>No saved runs.</p>\n");
    }
    html.push_str("</main>\n</body>\n</html>\n");
    html
}

fn measured_p95(run: &RunSummary) -> Option<f64> {
    run.ping_p95_ms
        .filter(|value| value.is_finite() && *value >= 0.0)
}

fn write_row(html: &mut String, position: usize, run: &RunSummary, baseline_usable: bool) {
    let status = match run.status {
        RunStatus::Complete => "Complete",
        RunStatus::Incomplete => "Incomplete",
        RunStatus::Errors => "Errors",
        RunStatus::Interrupted => "Interrupted",
    };
    let p95 = measured_p95(run);
    let latency = match (run.ping_p95_ms, p95) {
        (_, Some(value)) => number(value, 3),
        (None, None) => "Not measured".into(),
        (Some(_), None) => "Invalid".into(),
    };
    let baseline = if position == 1 { " (baseline)" } else { "" };
    let change = if position == 1 {
        "Reference".into()
    } else if baseline_usable
        && run.matches_baseline_config
        && !matches!(run.status, RunStatus::Interrupted)
        && p95.is_some()
    {
        match run
            .ping_p95_change_pct
            .filter(|value| value.is_finite() && *value >= -100.0)
        {
            Some(value) => {
                let sign = if value > 0.0 { "+" } else { "" };
                format!("{sign}{}%", number(value, 2))
            }
            None => "Not comparable".into(),
        }
    } else {
        "Not comparable".into()
    };
    let RunSummary {
        requested_connections,
        attempted,
        connected,
        error_count,
        ..
    } = run;
    // Dynamic content consists only of numbers and the fixed labels above.
    writeln!(
        html,
        "<tr><th scope=\"row\">{position}{baseline}</th><td>{status}</td>\
         <td class=\"number\">{requested_connections}</td><td class=\"number\">{attempted}</td>\
         <td class=\"number\">{connected}</td><td class=\"number\">{error_count}</td>\
         <td class=\"number\">{latency}</td><td class=\"number\">{change}</td></tr>"
    )
    .expect("writing to a String cannot fail");
}

fn number(value: f64, precision: usize) -> String {
    if value.abs() >= 1_000_000.0 {
        format!("{value:.precision$e}")
    } else {
        format!("{:.precision$}", if value == 0.0 { 0.0 } else { value })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trend::analyze_reports;

    #[test]
    fn renders_saved_runs_and_keeps_source_strings_out() {
        const FIRST: &[u8] = br#"{
          "schema_version":1,"target":"wss://fixture.invalid/secret-path",
          "behavior":"ping-pong","requested_connections":3,"connect_concurrency":2,
          "connect_timeout_seconds":1,"write_timeout_seconds":1,"close_timeout_seconds":1,
          "max_message_bytes":1024,"configured_duration_seconds":10,
          "ping_interval_seconds":1,"pong_timeout_seconds":1,
          "attempted":3,"connected":3,"interrupted":false,"errors":{},
          "ping_rtt":{"samples":5,"p95_ms":10}
        }"#;
        let mut second: serde_json::Value = serde_json::from_slice(FIRST).unwrap();
        second["errors"] = serde_json::json!({"<script>secret-error</script>": 2});
        second["ping_rtt"]["p95_ms"] = serde_json::json!(12.5);
        second["payload"] = serde_json::json!("secret-payload");
        let second = serde_json::to_vec(&second).unwrap();
        let html = render(&analyze_reports(&[FIRST, &second]).unwrap());
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("<table>"));
        assert!(html.contains("<th scope=\"row\">1 (baseline)</th><td>Complete</td>"));
        assert!(html.contains("<th scope=\"row\">2</th><td>Errors</td>"));
        assert!(html.contains("<td class=\"number\">2</td><td class=\"number\">12.500</td>"));
        assert!(html.contains("+25.00%"));
        for forbidden in ["secret-", "wss://", "<script", "<link", "src=", "url("] {
            assert!(!html.contains(forbidden), "unexpected {forbidden}");
        }
    }

    fn run(p95: Option<f64>, change: Option<f64>) -> RunSummary {
        RunSummary {
            index: 999,
            status: RunStatus::Incomplete,
            requested_connections: 3,
            attempted: 3,
            connected: 2,
            error_count: 0,
            ping_p95_ms: p95,
            matches_baseline_config: true,
            ping_p95_change_pct: change,
        }
    }

    #[test]
    fn handles_invalid_missing_and_incomparable_measurements() {
        let mut mismatch = run(Some(15.0), Some(50.0));
        mismatch.matches_baseline_config = false;
        let mut interrupted = run(Some(15.0), Some(50.0));
        interrupted.status = RunStatus::Interrupted;
        let html = render(&TrendReport {
            runs: vec![
                run(Some(10.0), Some(0.0)),
                run(None, None),
                run(Some(f64::NAN), Some(50.0)),
                run(Some(f64::INFINITY), None),
                run(Some(-0.5), None),
                run(Some(15.0), Some(f64::NEG_INFINITY)),
                mismatch,
                interrupted,
                run(Some(0.0), Some(-100.0)),
            ],
        });
        assert_eq!(html.matches(">Invalid</td>").count(), 3);
        assert_eq!(html.matches(">Not measured</td>").count(), 1);
        assert_eq!(html.matches(">Not comparable</td>").count(), 7);
        assert!(html.contains(">0.000</td><td class=\"number\">-100.00%</td>"));
        assert!(!html.contains("999"));
        assert!(!html.contains(">NaN"));
        assert!(!html.contains(">inf"));
        assert!(!html.contains(">-inf"));
    }

    #[test]
    fn handles_empty_trends_and_an_unusable_baseline() {
        let html = render(&TrendReport { runs: vec![] });
        assert!(html.contains("No saved runs."));
        assert!(!html.contains("<table>"));
        for baseline in [None, Some(0.0), Some(f64::INFINITY)] {
            let html = render(&TrendReport {
                runs: vec![run(baseline, None), run(Some(10.0), Some(50.0))],
            });
            assert!(html.contains("1 (baseline)"));
            assert!(html.contains(">Not comparable</td>"));
            assert!(!html.contains("+50.00%"));
        }
    }
}
