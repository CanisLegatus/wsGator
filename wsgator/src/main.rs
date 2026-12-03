mod archive;
mod check;
mod contract_demo;
mod digest;
mod metrics_export;
mod offline_view;

use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};
use tokio_util::sync::CancellationToken;
use wsgator::config::Config;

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
        let current = check::read_json(&self.report)?;
        let baseline = self.baseline.as_deref().map(check::read_json).transpose()?;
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
}

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args_os().len() == 1 {
        return interactive(false, None).await;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("check")) {
        return check::Check::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator check"))
                .chain(std::env::args_os().skip(2)),
        )
        .run();
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("metrics")) {
        let options = Metrics::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator metrics"))
                .chain(std::env::args_os().skip(2)),
        );
        return metrics(options);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("digest")) {
        let options = Digest::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator digest"))
                .chain(std::env::args_os().skip(2)),
        );
        let output = options.files.read().and_then(|(current, baseline)| {
            digest::render_markdown(&current, baseline.as_deref()).map_err(str::to_string)
        });
        return print_offline(output, "digest");
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("inspect")) {
        let options = Inspect::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator inspect"))
                .chain(std::env::args_os().skip(2)),
        );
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
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("lab")) {
        let options = Lab::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator lab"))
                .chain(std::env::args_os().skip(2)),
        );
        return run_lab(options).await;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("catalog")) {
        let options = Catalog::parse_from(
            std::iter::once(std::ffi::OsString::from("wsgator catalog"))
                .chain(std::env::args_os().skip(2)),
        );
        return catalog(options);
    }
    let matches = Config::command()
        .subcommand(Command::new("check").about("Check thresholds in a saved JSON report"))
        .subcommand(Command::new("metrics").about("Export a saved JSON report for Prometheus"))
        .subcommand(Command::new("digest").about("Summarize a saved JSON report in Markdown"))
        .subcommand(Command::new("inspect").about("Open saved reports in the terminal inspector"))
        .subcommand(Command::new("lab").about("Run a fixed demo on a built-in local fixture"))
        .subcommand(Command::new("catalog").about("List saved reports in a local directory"))
        .subcommand(
            Command::new("tui")
                .about("Open the persistent interactive control deck")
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
    if let Some(name @ ("check" | "metrics" | "digest" | "inspect" | "lab" | "catalog")) =
        matches.subcommand_name()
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
    } else if report.has_errors() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn interactive(no_profile: bool, matches: Option<&clap::ArgMatches>) -> ExitCode {
    match wsgator::tui::run(no_profile, matches).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wsGator: {error}");
            ExitCode::from(2)
        }
    }
}

fn metrics(options: Metrics) -> ExitCode {
    let output = check::read_json(&options.report)
        .and_then(|bytes| metrics_export::to_prometheus(&bytes).map_err(str::to_string));
    print_offline(output, "metrics")
}

fn print_offline(output: Result<String, String>, command: &str) -> ExitCode {
    let output = output.and_then(|text| {
        io::stdout()
            .lock()
            .write_all(text.as_bytes())
            .map_err(|e| e.to_string())
    });
    match output {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("wsGator {command}: {error}");
            ExitCode::from(2)
        }
    }
}

async fn run_lab(options: Lab) -> ExitCode {
    let report = match contract_demo::run_contract_demo().await {
        Ok(report) => report,
        Err(error) => {
            eprintln!("wsGator lab: {error}");
            return ExitCode::FAILURE;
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
    print_offline(Ok(message), "lab")
}

fn catalog(options: Catalog) -> ExitCode {
    use std::fmt::Write as _;
    let report = archive::list_archive(
        &options.directory,
        archive::MAX_ARCHIVE_FILES,
        options.problems,
    )
    .map(|entries| {
        if entries.is_empty() {
            return String::from("No matching wsGator reports.\n");
        }
        let mut out = String::new();
        writeln!(
            out,
            "{:<12}  {:>11}  {:>7}  {:>12}  REPORT",
            "STATUS", "CONNECTED", "ERRORS", "PING P95"
        )
        .unwrap();
        for entry in entries {
            use archive::ArchiveStatus::*;
            let status = match entry.status {
                Completed => "OK",
                Incomplete => "INCOMPLETE",
                Failed => "FAILED",
                Interrupted => "INTERRUPTED",
            };
            let connected = format!("{}/{}", entry.connected, entry.requested_connections);
            let latency = entry
                .heartbeat_p95_ms
                .map_or_else(|| "-".into(), |n| format!("{n:.3} ms"));
            writeln!(
                out,
                "{status:<12}  {connected:>11}  {:>7}  {latency:>12}  {}",
                entry.error_count, entry.file_name
            )
            .unwrap();
        }
        out
    })
    .map_err(|error| error.to_string());
    print_offline(report, "catalog")
}
