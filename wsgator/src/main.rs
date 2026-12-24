mod archive;
mod archive_view;
mod bench;
mod check;
mod contract_demo;
mod digest;
mod grpc_capture;
mod html_report;
mod junit_report;
mod metrics_export;
mod offline_view;
mod probe;
mod recovery;
mod sse_capture;
#[cfg(not(feature = "diagnostic-container"))]
mod tools;
mod trend;
mod workbench;

#[cfg(not(feature = "diagnostic-container"))]
use clap::{Arg, ArgAction, CommandFactory, FromArgMatches};
use clap::{Command, Parser};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
#[cfg(not(feature = "diagnostic-container"))]
use {tokio_util::sync::CancellationToken, wsgator::config::Config};

#[derive(Parser)]
#[command(
    name = "wsgator metrics",
    about = "Export a saved report in Prometheus text format"
)]
struct Metrics {
    /// wsGator JSON report (schema v1)
    report: PathBuf,
}

#[derive(clap::Args)]
struct ReportPair {
    /// wsGator JSON report (schema v1)
    report: PathBuf,
    /// Optional previous report
    #[arg(long)]
    baseline: Option<PathBuf>,
}

impl ReportPair {
    fn read(&self) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
        let current = check::read_local_input(&self.report)?;
        let baseline = self
            .baseline
            .as_deref()
            .map(check::read_local_input)
            .transpose()?;
        Ok((current, baseline))
    }
}

#[derive(Parser)]
#[command(
    name = "wsgator digest",
    about = "Summarize a saved report in Markdown"
)]
struct Digest {
    #[command(flatten)]
    files: ReportPair,
}

#[derive(Parser)]
#[command(
    name = "wsgator inspect",
    about = "Open saved reports in the offline terminal inspector"
)]
struct Inspect {
    #[command(flatten)]
    files: ReportPair,
}

#[derive(Parser)]
#[command(
    name = "wsgator lab",
    about = "Run a fixed WebSocket lab on a built-in local fixture"
)]
struct Lab {
    /// Write one JSON result to stdout
    #[arg(long)]
    json: bool,
    /// Select a fixed case on the bundled loopback fixture
    #[arg(long, value_enum, default_value = "healthy")]
    case: LabCaseArg,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum LabCaseArg {
    Healthy,
    WrongEvent,
    WrongAck,
}

impl LabCaseArg {
    fn label(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::WrongEvent => "wrong-event",
            Self::WrongAck => "wrong-ack",
        }
    }

    fn expected_stage(self) -> Option<&'static str> {
        match self {
            Self::Healthy => None,
            Self::WrongEvent => Some("event"),
            Self::WrongAck => Some("subscription"),
        }
    }
}

#[derive(Parser)]
#[command(
    name = "wsgator catalog",
    about = "List saved reports in one local directory"
)]
struct Catalog {
    /// Local directory of reports (not recursive)
    directory: PathBuf,
    /// Include only failed, interrupted or incomplete runs
    #[arg(long)]
    problems: bool,
    /// Write one JSON index to stdout instead of a terminal table
    #[arg(long)]
    json: bool,
    /// Evaluate each entry against one local policy with absolute thresholds
    #[arg(long)]
    policy: Option<PathBuf>,
}

#[derive(Parser)]
#[command(
    name = "wsgator recovery",
    about = "Check sustained recovery in saved measurement windows"
)]
struct Recovery {
    /// Local JSON file of consecutive measurement windows
    input: PathBuf,
    /// Write one JSON result to stdout
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
#[command(
    name = "wsgator probe",
    about = "Check reachability with one WebSocket connection and one Ping"
)]
struct Probe {
    /// Authorized WebSocket URL (wss://, or ws:// on a loopback IP)
    #[arg(long)]
    url: String,
    /// Write one JSON result to stdout (also on failure)
    #[arg(long)]
    json: bool,
}

#[derive(Parser)]
#[command(
    name = "wsgator browse",
    about = "Choose saved reports and a baseline in the terminal"
)]
struct Browse {
    /// Local directory of reports (not recursive)
    directory: PathBuf,
    /// Include only failed, interrupted or incomplete runs
    #[arg(long)]
    problems: bool,
    /// Evaluate each entry against one local policy with absolute thresholds
    #[arg(long)]
    policy: Option<PathBuf>,
}

#[derive(Parser)]
#[command(
    name = "wsgator sse",
    about = "Summarize a saved Server-Sent Events capture without networking"
)]
struct Sse {
    /// Local text/event-stream capture (up to 2 MiB)
    capture: PathBuf,
    /// Write aggregate statistics as one JSON document
    #[arg(long)]
    json: bool,
    /// Require exactly this number of complete events
    #[arg(long)]
    expect_events: Option<u64>,
    /// Fail if the capture has an unfinished final block
    #[arg(long)]
    require_complete: bool,
}

#[derive(Parser)]
#[command(
    name = "wsgator grpc",
    about = "Check framing in a saved gRPC envelope stream without networking"
)]
struct GrpcCapture {
    /// Local raw envelope sequence (up to 2 MiB; not HTTP/2 or PCAP)
    capture: PathBuf,
    /// Write aggregate statistics and verdict as one JSON document
    #[arg(long)]
    json: bool,
    /// Require exactly this number of complete messages
    #[arg(long)]
    expect_messages: Option<u64>,
}

#[derive(Parser)]
#[command(
    name = "wsgator trend",
    about = "Compare a sequence of saved reports without networking"
)]
struct Trend {
    /// Saved reports in the order to compare, baseline first (2 to 32)
    #[arg(required = true, num_args = 2..=32)]
    reports: Vec<PathBuf>,
    /// Write one aggregate JSON document
    #[arg(long)]
    json: bool,
    /// Write a standalone HTML summary (use a redirect to save it)
    #[arg(long, conflicts_with_all = ["json", "junit", "max_ping_p95_increase_pct"])]
    html: bool,
    /// Write a JUnit XML report of the trend gate
    #[arg(long, conflicts_with = "json")]
    junit: bool,
    /// Fail if a comparable run exceeds this percentage increase from the baseline
    #[arg(long, value_parser = check::nonnegative)]
    max_ping_p95_increase_pct: Option<f64>,
}

fn direct_args<T: Parser>(name: &str) -> T {
    T::parse_from(
        std::iter::once(std::ffi::OsString::from(format!("wsgator {name}")))
            .chain(std::env::args_os().skip(2)),
    )
}

fn with_diagnostic_commands(root: Command) -> Command {
    let root =
        root.subcommand(Command::new("probe").about("Check one authorized WebSocket endpoint"));
    root.subcommand(Command::new("check").about("Check thresholds in a saved JSON report"))
        .subcommand(Command::new("metrics").about("Export a saved JSON report for Prometheus"))
        .subcommand(Command::new("digest").about("Summarize a saved JSON report in Markdown"))
        .subcommand(Command::new("inspect").about("Open saved reports in the terminal inspector"))
        .subcommand(Command::new("lab").about("Run a fixed demo on a built-in local fixture"))
        .subcommand(Command::new("bench").about("Run bounded loopback profiles and music"))
        .subcommand(Command::new("catalog").about("List saved reports in a local directory"))
        .subcommand(Command::new("browse").about("Choose saved reports in the terminal"))
        .subcommand(Command::new("sse").about("Summarize a saved SSE capture"))
        .subcommand(Command::new("grpc").about("Check saved gRPC envelope framing"))
        .subcommand(Command::new("trend").about("Compare a sequence of saved reports"))
        .subcommand(
            Command::new("recovery").about("Check sustained recovery in saved measurement windows"),
        )
}

#[tokio::main]
async fn main() -> ExitCode {
    let first = std::env::args_os().nth(1);
    if first.is_none()
        || (first.as_deref() == Some(std::ffi::OsStr::new("tui")) && std::env::args_os().len() == 2)
    {
        return unified().await;
    }
    match first.as_deref().and_then(std::ffi::OsStr::to_str) {
        Some("check") => return check_result(direct_args("check")).emit(),
        Some("metrics") => return metrics(direct_args("metrics")).emit(),
        Some("digest") => return digest_result(direct_args("digest")).emit(),
        Some("inspect") => {
            let options = direct_args::<Inspect>("inspect");
            return match offline_view::run(&options.files.report, options.files.baseline.as_deref())
                .await
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("wsGator inspect: {error}");
                    ExitCode::from(2)
                }
            };
        }
        Some("lab") => return run_lab(direct_args("lab")).await.emit(),
        Some("catalog") => return catalog(direct_args("catalog")).emit(),
        Some("bench") => return direct_args::<bench::Bench>("bench").execute().await,
        Some("browse") => return browse(direct_args("browse")).await,
        Some("sse") => return sse(direct_args("sse")).emit(),
        Some("grpc") => return grpc_capture_summary(direct_args("grpc")).emit(),
        Some("trend") => return trend_summary(direct_args("trend")).emit(),
        Some("recovery") => return recovery(direct_args("recovery")).emit(),
        Some("probe") => return run_probe(direct_args("probe")).await.emit(),
        _ => {}
    }
    #[cfg(feature = "diagnostic-container")]
    {
        let root = with_diagnostic_commands(
            Command::new("wsgator")
                .about("wsGator diagnostic container (no load generation)")
                .version(env!("CARGO_PKG_VERSION"))
                .arg_required_else_help(true),
        )
        .subcommand(Command::new("tui").about("Open the unified terminal workbench"));
        root.get_matches();
        ExitCode::SUCCESS
    }
    #[cfg(not(feature = "diagnostic-container"))]
    full_cli().await
}

#[cfg(not(feature = "diagnostic-container"))]
async fn full_cli() -> ExitCode {
    let matches = with_diagnostic_commands(Config::command())
        .subcommand(
            Command::new("tui")
                .about("Open the workbench; options select the native control deck")
                .arg(
                    Arg::new("classic")
                        .long("classic")
                        .action(ArgAction::SetTrue)
                        .help("Open the native load control deck directly"),
                )
                .arg(
                    Arg::new("no-profile")
                        .long("no-profile")
                        .action(ArgAction::SetTrue)
                        .help("Do not read or write the local settings profile"),
                ),
        )
        .get_matches();
    if let Some(("tui", args)) = matches.subcommand() {
        return interactive(args.get_flag("no-profile"), Some(&matches)).await;
    }
    if let Some(
        name @ ("check" | "metrics" | "digest" | "inspect" | "lab" | "bench" | "catalog" | "browse"
        | "recovery" | "probe"),
    ) = matches.subcommand_name()
    {
        Config::command()
            .error(
                clap::error::ErrorKind::InvalidSubcommand,
                format!("put {name} before its arguments: wsgator {name} --help"),
            )
            .exit();
    }
    let config = Config::from_arg_matches(&matches).unwrap_or_else(|e| e.exit());
    let json_path = config.json.clone();
    let stop = CancellationToken::new();
    let run = wsgator::run(config, stop.clone());
    tokio::pin!(run);
    let result = tokio::select! {
        result = &mut run => result,
        signal = tokio::signal::ctrl_c() => {
            if let Err(e) = signal { eprintln!("Cannot listen for Ctrl+C: {e}"); }
            stop.cancel();
            eprintln!("Stopping clients and collecting the report…");
            run.await
        }
    };
    let report = match result {
        Ok(report) => report,
        Err(e) => {
            eprintln!("wsGator: {e}");
            return ExitCode::from(2);
        }
    };
    let summary = report.summary();
    if json_path.as_deref() == Some(Path::new("-")) {
        eprint!("{summary}");
    } else if let Err(e) = io::stdout().lock().write_all(summary.as_bytes()) {
        eprintln!("Cannot write summary: {e}");
        return ExitCode::from(2);
    }
    if let Some(path) = json_path {
        let mut json = serde_json::to_vec_pretty(&report).expect("report serializes");
        json.push(b'\n');
        let result = if path == Path::new("-") {
            io::stdout().lock().write_all(&json)
        } else {
            std::fs::write(&path, json)
        };
        if let Err(e) = result {
            eprintln!("Cannot write JSON report: {e}");
            return ExitCode::from(2);
        }
    }
    if report.interrupted {
        ExitCode::from(130)
    } else if report.has_errors() || report.missed_planned_load() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn unified() -> ExitCode {
    match workbench::run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wsGator: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(not(feature = "diagnostic-container"))]
async fn interactive(no_profile: bool, matches: Option<&clap::ArgMatches>) -> ExitCode {
    match wsgator::tui::run_with_tools(no_profile, matches, Some(&mut tools::Tools::default()))
        .await
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wsGator: {error}");
            ExitCode::from(2)
        }
    }
}

/// CLI and interactive tools share the same verdict and exact export bytes.
struct Output {
    code: u8,
    text: String,
    stderr: bool,
}
impl Output {
    fn report(text: String, failed: bool) -> Self {
        Self {
            code: u8::from(failed),
            text,
            stderr: false,
        }
    }
    fn error(text: String) -> Self {
        Self {
            code: 2,
            text,
            stderr: true,
        }
    }
    fn failure(text: String) -> Self {
        Self {
            code: 1,
            text,
            stderr: true,
        }
    }
    fn emit(self) -> ExitCode {
        if self.stderr {
            eprintln!("{}", self.text);
        } else if let Err(e) = io::stdout().lock().write_all(self.text.as_bytes()) {
            eprintln!("wsGator: {e}");
            return ExitCode::from(2);
        }
        ExitCode::from(self.code)
    }
}
fn check_result(options: check::Check) -> Output {
    match options.evaluate() {
        Ok(f) if f.is_empty() => Output::report(
            "PASS: report meets all requested thresholds\n".into(),
            false,
        ),
        Ok(f) => Output::failure(format!("FAIL: {}", f.join("\nFAIL: "))),
        Err(e) => Output::error(format!("wsGator check: {e}")),
    }
}
fn digest_result(options: Digest) -> Output {
    let output = options.files.read().and_then(|(current, baseline)| {
        digest::render_markdown(&current, baseline.as_deref()).map_err(str::to_string)
    });
    offline(output, "digest")
}
fn metrics(options: Metrics) -> Output {
    let output = check::read_local_input(&options.report)
        .and_then(|bytes| metrics_export::to_prometheus(&bytes).map_err(str::to_string));
    offline(output, "metrics")
}
fn offline(result: Result<String, String>, name: &str) -> Output {
    match result {
        Ok(text) => Output::report(text, false),
        Err(e) => Output::error(format!("wsGator {name}: {e}")),
    }
}

async fn run_lab(options: Lab) -> Output {
    use contract_demo::LabCase;
    let case = options.case;
    let run = match case {
        LabCaseArg::Healthy => contract_demo::run_contract_demo().await,
        LabCaseArg::WrongEvent => contract_demo::run_lab_case(LabCase::WrongEventId).await,
        LabCaseArg::WrongAck => contract_demo::run_lab_case(LabCase::WrongSubscriptionAck).await,
    };
    let report = match run {
        Ok(report) => report,
        Err(error) => {
            let stage = error
                .step()
                .map(contract_demo::Step::as_str)
                .unwrap_or("deadline");
            let expected = case.expected_stage() == Some(stage);
            if options.json {
                let value = serde_json::json!({
                    "lab_schema_version": 1,
                    "result": "fail",
                    "scope": "built-in-loopback-only",
                    "case": case.label(),
                    "stage": stage,
                    "expected_fault_detected": expected,
                    "message": error.to_string(),
                });
                return Output::report(format!("{value}\n"), true);
            } else if expected {
                return Output::failure(format!("EXPECTED FIXTURE FAILURE: {error}"));
            } else {
                return Output::failure(format!("wsGator lab: {error}"));
            }
        }
    };
    let ms = |value: std::time::Duration| value.as_secs_f64() * 1000.0;
    let ping = ms(report.ping_rtt);
    let subscribe = ms(report.subscription_latency);
    let event = ms(report.event_latency);
    let message = if options.json {
        let result = serde_json::json!({
            "lab_schema_version": 1,
            "result": "pass",
            "scope": "built-in-loopback-only",
            "case": case.label(),
            "ping_rtt_ms": ping,
            "subscription_ack_ms": subscribe,
            "expected_event_ms": event,
        });
        format!("{result}\n")
    } else {
        format!(
            "wsGator lab · built-in loopback only\nPASS: handshake, heartbeat, subscription, expected event and graceful close\n  Ping/Pong RTT: {ping:.3} ms\n  Subscription acknowledgment: {subscribe:.3} ms\n  Expected application event: {event:.3} ms\n"
        )
    };
    offline(Ok(message), "lab")
}

fn catalog(options: Catalog) -> Output {
    use std::fmt::Write as _;
    let report = policy_catalog(
        &options.directory,
        options.policy.as_deref(),
        options.problems,
    )
    .map(|entries| {
        let verdict = |failures: &[String]| if failures.is_empty() { "pass" } else { "fail" };
        if options.json {
            let reports: Vec<_> = entries
                .into_iter()
                .map(|(entry, failures)| {
                    serde_json::json!({
                        "display_name": entry.file_name,
                        "status": entry.status.label(),
                        "connected": entry.connected,
                        "requested_connections": entry.requested_connections,
                        "recorded_errors": entry.error_count.to_string(),
                        "heartbeat_p95_ms": entry.heartbeat_p95_ms,
                        "policy_verdict": failures.as_deref().map(verdict),
                        "policy_failures": failures,
                    })
                })
                .collect();
            let index = serde_json::json!({"archive_schema_version": 1, "reports": reports});
            return format!("{index}\n");
        }
        if entries.is_empty() {
            return String::from("No matching wsGator reports.\n");
        }
        let mut out = String::new();
        if options.policy.is_some() {
            writeln!(
                out,
                "{:<12}  {:>11}  {:>7}  {:>12}  {:>4}  REPORT",
                "STATUS", "CONNECTED", "ERRORS", "PING P95", "GATE"
            )
            .unwrap();
        } else {
            writeln!(
                out,
                "{:<12}  {:>11}  {:>7}  {:>12}  REPORT",
                "STATUS", "CONNECTED", "ERRORS", "PING P95"
            )
            .unwrap();
        }
        for (entry, failures) in entries {
            let status = entry.status.label();
            let connected = format!("{}/{}", entry.connected, entry.requested_connections);
            let latency = entry
                .heartbeat_p95_ms
                .map_or_else(|| "-".into(), |n| format!("{n:.3} ms"));
            write!(
                out,
                "{status:<12}  {connected:>11}  {:>7}  {latency:>12}",
                entry.error_count
            )
            .unwrap();
            if let Some(failures) = &failures {
                write!(out, "  {:>4}", verdict(failures).to_ascii_uppercase()).unwrap();
            }
            writeln!(out, "  {}", entry.file_name).unwrap();
            if options.problems
                && let Some(failures) = failures
            {
                for failure in failures {
                    writeln!(out, "    {failure}").unwrap();
                }
            }
        }
        out
    });
    offline(report, "catalog")
}

fn recovery(options: Recovery) -> Output {
    use recovery::RecoveryResult;
    let result = check::read_local_input(&options.input)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| "input must be UTF-8".into()))
        .and_then(|text| {
            recovery::analyze_recovery(&text).map_err(|error| {
                match error {
                    recovery::RecoveryError::Json => "invalid recovery JSON",
                    recovery::RecoveryError::Limits => "invalid recovery limits",
                    recovery::RecoveryError::Window => "invalid measurement window or ordering",
                }
                .to_owned()
            })
        });
    let result = match result {
        Ok(result) => result,
        Err(error) => return offline(Err(error), "recovery"),
    };
    let output = if options.json {
        serde_json::to_string(&result)
            .map(|s| s + "\n")
            .map_err(|_| "cannot serialize recovery result".into())
    } else {
        Ok(match result {
            RecoveryResult::Recovered { confirmed_at_ms } => {
                format!("RECOVERED: confirmed at {confirmed_at_ms} ms after the event.\n")
            }
            RecoveryResult::NotObserved => {
                "NOT OBSERVED: insufficient consecutive healthy windows.\n".into()
            }
        })
    };
    let mut out = offline(output, "recovery");
    if out.code == 0 && result == RecoveryResult::NotObserved {
        out.code = 1;
    }
    out
}

async fn run_probe(options: Probe) -> Output {
    let ms = |value: std::time::Duration| value.as_secs_f64() * 1000.0;
    match probe::probe(&options.url).await {
        Ok(result) => {
            let tcp = ms(result.tcp_latency);
            let tls = result.tls_latency.map(ms);
            let upgrade = ms(result.upgrade_latency);
            let pong = ms(result.heartbeat_latency);
            let text = if options.json {
                let value = serde_json::json!({
                    "probe_schema_version": 1,
                    "status": "pass",
                    "tcp_ms": tcp,
                    "tls_ms": tls,
                    "upgrade_ms": upgrade,
                    "pong_ms": pong,
                });
                format!("{value}\n")
            } else {
                let tls = tls.map_or_else(
                    || "not used (loopback only)".into(),
                    |n| format!("{n:.3} ms"),
                );
                format!(
                    "PASS: WebSocket reachable; matching Pong received.\n  TCP      {tcp:.3} ms\n  TLS      {tls}\n  Upgrade  {upgrade:.3} ms\n  Pong     {pong:.3} ms\n"
                )
            };
            Output::report(text, false)
        }
        Err(error) => {
            let code = if error.stage() == "input" { 2 } else { 1 };
            if options.json {
                let value = serde_json::json!({
                    "probe_schema_version": 1,
                    "status": "fail",
                    "stage": error.stage(),
                    "message": error.to_string(),
                });
                Output {
                    code,
                    text: format!("{value}\n"),
                    stderr: false,
                }
            } else {
                Output {
                    code,
                    text: format!("FAIL [{}]: {error}.", error.stage()),
                    stderr: true,
                }
            }
        }
    }
}

async fn browse(options: Browse) -> ExitCode {
    if let Err(error) = browse_reports(options).await {
        eprintln!("wsGator browse: {error}");
        return ExitCode::from(2);
    }
    ExitCode::SUCCESS
}

async fn browse_reports(options: Browse) -> Result<(), String> {
    let entries = policy_catalog(
        &options.directory,
        options.policy.as_deref(),
        options.problems,
    )?;
    let labels = archive_labels(&entries);
    let Some(selection) = archive_view::select_archive(&labels)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Ok(());
    };
    let report = entries
        .get(selection.current)
        .ok_or("report selection is no longer available")?;
    let baseline = selection
        .baseline
        .filter(|&index| index != selection.current)
        .and_then(|index| entries.get(index))
        .map(|(entry, _)| entry.source_path.as_path());
    offline_view::run(&report.0.source_path, baseline).await
}

fn archive_labels(entries: &[CatalogEntry]) -> Vec<archive_view::ArchiveEntry> {
    entries
        .iter()
        .map(|(entry, failures)| archive_view::ArchiveEntry {
            display_name: entry.file_name.clone(),
            status: if entry.status == archive::ArchiveStatus::Completed
                && failures
                    .as_ref()
                    .is_some_and(|failures| !failures.is_empty())
            {
                "GATE FAIL"
            } else {
                entry.status.label()
            },
            coverage_pct: Some(
                100.0 * entry.connected as f64 / f64::from(entry.requested_connections),
            ),
            errors: Some(entry.error_count),
            p95_ms: entry.heartbeat_p95_ms,
        })
        .collect()
}

type CatalogEntry = (archive::ArchiveEntry, Option<Vec<String>>);

fn policy_catalog(
    directory: &Path,
    policy_path: Option<&Path>,
    problems: bool,
) -> Result<Vec<CatalogEntry>, String> {
    let policy = policy_path.map(check::Policy::for_archive).transpose()?;
    let entries = archive::list_archive(directory, archive::MAX_ARCHIVE_FILES, false)
        .map_err(|error| error.to_string())?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let failures = policy.as_ref().map(|p| {
                p.absolute_failures(
                    entry.status == archive::ArchiveStatus::Interrupted,
                    entry.connected,
                    entry.error_count,
                    entry.heartbeat_p95_ms,
                )
            });
            let failed = failures
                .as_ref()
                .is_some_and(|failures| !failures.is_empty());
            if problems && entry.status == archive::ArchiveStatus::Completed && !failed {
                None
            } else {
                Some((entry, failures))
            }
        })
        .collect())
}

fn trend_summary(options: Trend) -> Output {
    let inputs = options
        .reports
        .iter()
        .enumerate()
        .map(|(index, file)| {
            check::read_local_input(file).map_err(|error| format!("run {}: {error}", index + 1))
        })
        .collect::<Result<Vec<_>, _>>();
    let report = match inputs.and_then(|entries| {
        let bytes: Vec<_> = entries.iter().map(Vec::as_slice).collect();
        trend::analyze_reports(&bytes)
    }) {
        Ok(report) => report,
        Err(error) => return offline(Err(error), "trend"),
    };
    if options.html {
        return offline(Ok(html_report::render(&report)), "trend");
    }
    let worst_run = report.worst_comparable_run().map(|run| run.index);
    let first_regression = options
        .max_ping_p95_increase_pct
        .and_then(|threshold| report.first_regression(threshold).map(|run| run.index));
    let mut failures = Vec::new();
    if let Some(threshold) = options.max_ping_p95_increase_pct {
        use {junit_report::GateFailure, trend::RunStatus};
        for row in &report.runs {
            if row.status != RunStatus::Complete {
                failures.push(GateFailure::UncleanRun(row.index));
            }
            if row.ping_p95_change_pct.is_none() {
                failures.push(GateFailure::IncomparableRun(row.index));
            }
        }
        if let Some(index) = first_regression {
            failures.push(GateFailure::Regression { index, threshold });
        }
    }
    let failed = !failures.is_empty();
    let verdict = if options.max_ping_p95_increase_pct.is_none() {
        "not_requested"
    } else if failed {
        "fail"
    } else {
        "pass"
    };
    let output = if options.junit {
        junit_report::render(options.max_ping_p95_increase_pct.is_some(), &failures)
    } else if options.json {
        let value = serde_json::json!({
            "trend_schema_version": 1,
            "summary": report,
            "worst_comparable_run": worst_run,
            "first_regression": first_regression,
            "verdict": verdict,
            "failures": failures.iter().map(ToString::to_string).collect::<Vec<_>>(),
        });
        format!("{value}\n")
    } else {
        let mut output = String::from(
            "wsGator trend · saved reports only (run 1 is baseline)\n  Run  Status       Conn.        Errors      p95 ms      vs run 1\n",
        );
        for row in &report.runs {
            let status = match row.status {
                trend::RunStatus::Complete => "complete",
                trend::RunStatus::Incomplete => "incomplete",
                trend::RunStatus::Errors => "errors",
                trend::RunStatus::Interrupted => "interrupted",
            };
            let connections = format!("{}/{}", row.connected, row.requested_connections);
            let p95 = row
                .ping_p95_ms
                .map_or_else(|| "n/a".into(), |value| format!("{value:.2}"));
            let change = row.ping_p95_change_pct.map_or_else(
                || {
                    if !row.matches_baseline_config {
                        "different settings".into()
                    } else {
                        "n/a".into()
                    }
                },
                |value| format!("{value:+.2}%"),
            );
            output.push_str(&format!(
                "  {:>3}  {status:<12} {connections:<12} {:>6} {:>11}  {change:>13}\n",
                row.index, row.error_count, p95
            ));
        }
        if let Some(index) = worst_run {
            output.push_str(&format!(
                "  Highest comparable p95 after baseline: run {index}\n"
            ));
        }
        if verdict == "pass" {
            output.push_str("PASS: all reports meet the p95 gate.\n");
        }
        for detail in failures {
            output.push_str(&format!("FAIL: {detail}\n"));
        }
        output
    };
    Output::report(output, failed)
}

fn grpc_capture_summary(options: GrpcCapture) -> Output {
    use grpc_capture::CaptureIssue;

    let report = match check::read_local_input(&options.capture).and_then(|bytes| {
        grpc_capture::analyze_capture(bytes.as_slice()).map_err(|error| error.to_string())
    }) {
        Ok(report) => report,
        Err(error) => return offline(Err(error), "grpc"),
    };
    let mut failures = Vec::new();
    if let Some(issue) = &report.issue {
        failures.push(
            match issue {
                CaptureIssue::TruncatedHeader => "truncated envelope header",
                CaptureIssue::TruncatedPayload => "truncated envelope payload",
                CaptureIssue::InvalidCompressionFlag => "invalid compression flag",
            }
            .to_string(),
        );
    }
    if let Some(expected) = options.expect_messages
        && report.messages != expected
    {
        failures.push(format!(
            "expected {expected} complete messages; observed {}",
            report.messages
        ));
    }
    let failed = !failures.is_empty();
    let output = if options.json {
        let value = serde_json::json!({
            "grpc_capture_schema_version": 1,
            "summary": report,
            "verdict": if failed { "fail" } else { "pass" },
            "failures": failures,
        });
        format!("{value}\n")
    } else {
        let mut output = format!(
            "wsGator gRPC · saved envelopes only\n  Complete messages  {}\n  Compressed flag    {}\n  Stored body bytes  {} (excludes headers)\n",
            report.messages, report.compressed_messages, report.payload_bytes
        );
        if failed {
            for detail in failures {
                output.push_str(&format!("FAIL: {detail}\n"));
            }
        } else {
            output.push_str("PASS: envelope framing is complete (payloads not validated).\n");
        }
        output
    };
    Output::report(output, failed)
}

fn sse(options: Sse) -> Output {
    let report = match check::read_local_input(&options.capture).and_then(|bytes| {
        sse_capture::analyze_capture(bytes.as_slice()).map_err(|error| error.to_string())
    }) {
        Ok(report) => report,
        Err(error) => return offline(Err(error), "sse"),
    };
    let mut failures = Vec::new();
    if let Some(expected) = options.expect_events
        && report.events != expected
    {
        failures.push(format!(
            "expected {expected} complete events; observed {}",
            report.events
        ));
    }
    if options.require_complete && report.incomplete_block {
        failures.push("unfinished final block".into());
    }
    let failed = !failures.is_empty();
    let checked = options.require_complete || options.expect_events.is_some();
    let output = if options.json {
        let value = serde_json::json!({
            "sse_capture_schema_version": 1,
            "summary": report,
            "verdict": if !checked { "not_requested" } else if failed { "fail" } else { "pass" },
            "failures": failures,
        });
        format!("{value}\n")
    } else {
        let tail = if report.incomplete_block {
            "present; not dispatched"
        } else {
            "none"
        };
        let mut output = format!(
            "wsGator SSE · saved capture only\n  Complete events   {} ({} default, {} named)\n  Comments          {}\n  Retry directives  {} (counted, never executed)\n  Data bytes        {}\n  Incomplete tail   {tail}\n",
            report.events,
            report.default_events,
            report.named_events,
            report.comments,
            report.valid_retry_directives,
            report.data_bytes
        );
        if checked && !failed {
            output.push_str("PASS: capture meets the requested checks.\n");
        }
        for detail in failures {
            output.push_str(&format!("FAIL: {detail}\n"));
        }
        output
    };
    Output::report(output, failed)
}
