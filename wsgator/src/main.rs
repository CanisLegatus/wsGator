mod check;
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
    let matches = Config::command()
        .subcommand(Command::new("check").about("Check thresholds in a saved JSON report"))
        .subcommand(Command::new("metrics").about("Export a saved JSON report for Prometheus"))
        .subcommand(Command::new("digest").about("Summarize a saved JSON report in Markdown"))
        .subcommand(Command::new("inspect").about("Open saved reports in the terminal inspector"))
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
    if let Some(name @ ("check" | "metrics" | "digest" | "inspect")) = matches.subcommand_name() {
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
