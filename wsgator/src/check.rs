use clap::{ArgGroup, Parser};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "wsgator check",
    about = "Check a saved JSON report without connecting to a server"
)]
#[command(group(ArgGroup::new("criteria").required(true).multiple(true).args([
    "min_connected", "max_errors", "max_ping_p95_ms", "max_ping_p95_increase_pct", "policy",
])))]
pub(crate) struct Check {
    /// wsGator JSON report (schema v1)
    report: PathBuf,
    /// Reusable JSON thresholds file instead of individual threshold flags
    #[arg(long, conflicts_with_all = ["min_connected", "max_errors", "max_ping_p95_ms", "max_ping_p95_increase_pct"])]
    policy: Option<PathBuf>,
    /// Minimum number of successfully connected clients
    #[arg(long)]
    min_connected: Option<u64>,
    /// Maximum total recorded errors (includes incomplete load)
    #[arg(long)]
    max_errors: Option<u64>,
    /// Maximum Ping/Pong p95 in milliseconds
    #[arg(long, value_parser = nonnegative)]
    max_ping_p95_ms: Option<f64>,
    /// Compare to a previous report from the same benchmark settings
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Maximum percentage increase in Ping/Pong p95 versus the baseline
    #[arg(long, requires = "baseline", value_parser = nonnegative)]
    max_ping_p95_increase_pct: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    min_connected: Option<u64>,
    max_errors: Option<u64>,
    max_ping_p95_ms: Option<f64>,
    max_ping_p95_increase_pct: Option<f64>,
}

#[derive(Deserialize)]
struct Report {
    schema_version: u32,
    target: Option<String>,
    connect_concurrency: Option<u32>,
    connect_timeout_seconds: Option<f64>,
    write_timeout_seconds: Option<f64>,
    close_timeout_seconds: Option<f64>,
    max_message_bytes: Option<u32>,
    subprotocol: Option<String>,
    #[serde(default)]
    missed_send_slots: u64,
    behavior: String,
    requested_connections: u64,
    connected: u64,
    errors: BTreeMap<String, u64>,
    interrupted: bool,
    configured_duration_seconds: f64,
    ping_interval_seconds: Option<f64>,
    pong_timeout_seconds: Option<f64>,
    load_profile: Option<String>,
    ping_rtt: Option<Latency>,
}

#[derive(Deserialize)]
struct Latency {
    samples: u64,
    p95_ms: f64,
}

pub(crate) fn nonnegative(input: &str) -> Result<f64, String> {
    let n: f64 = input.parse().map_err(|_| "expected a number")?;
    if n.is_finite() && n >= 0.0 {
        Ok(n)
    } else {
        Err("expected a finite nonnegative number".into())
    }
}

pub(crate) fn read_local_input(path: &Path) -> Result<Vec<u8>, String> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    if !path
        .metadata()
        .map_err(|e| format!("cannot open local input: {e}"))?
        .is_file()
    {
        return Err("local input must be a regular file".into());
    }
    let file = File::open(path).map_err(|e| format!("cannot open local input: {e}"))?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read local input: {e}"))?;
    if bytes.len() as u64 > LIMIT {
        return Err("local input exceeds 2 MiB".into());
    }
    Ok(bytes)
}

impl Report {
    fn read(path: &Path) -> Result<Self, String> {
        let value: serde_json::Value =
            serde_json::from_slice(&read_local_input(path)?).map_err(|e| {
                format!(
                    "invalid report JSON at line {}, column {}",
                    e.line(),
                    e.column()
                )
            })?;
        if value.get("schema_version").and_then(|v| v.as_u64()) != Some(1) {
            return Err("expected report schema_version 1".into());
        }
        let report: Self = serde_json::from_value(value).map_err(|_| "invalid report fields")?;
        if report.schema_version != 1
            || !matches!(
                report.behavior.as_str(),
                "silent" | "ping-pong" | "flood-text" | "flood-binary"
            )
            || report.requested_connections == 0
            || report.connected > report.requested_connections
            || report.configured_duration_seconds <= 0.0
            || report.ping_rtt.as_ref().is_some_and(|x| x.p95_ms < 0.0)
        {
            return Err("invalid run settings or metrics in report".into());
        }
        Ok(report)
    }

    fn ping_p95(&self) -> Option<f64> {
        self.ping_rtt
            .as_ref()
            .filter(|x| x.samples > 0)
            .map(|x| x.p95_ms)
    }

    fn same_ping_settings(&self, other: &Self) -> bool {
        let endpoint = |value: &Option<String>| {
            let mut url = url::Url::parse(value.as_deref()?).ok()?;
            url.set_query(None);
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            Some(url)
        };
        endpoint(&self.target).is_some()
            && endpoint(&self.target) == endpoint(&other.target)
            && self.connect_concurrency.is_some()
            && self.connect_concurrency == other.connect_concurrency
            && self.connect_timeout_seconds.is_some()
            && self.connect_timeout_seconds == other.connect_timeout_seconds
            && self.write_timeout_seconds.is_some()
            && self.write_timeout_seconds == other.write_timeout_seconds
            && self.close_timeout_seconds.is_some()
            && self.close_timeout_seconds == other.close_timeout_seconds
            && self.max_message_bytes.is_some()
            && self.max_message_bytes == other.max_message_bytes
            && self.subprotocol == other.subprotocol
            && self.behavior == "ping-pong"
            && other.behavior == "ping-pong"
            && self.requested_connections == other.requested_connections
            && self.configured_duration_seconds == other.configured_duration_seconds
            && self.ping_interval_seconds.is_some()
            && self.ping_interval_seconds == other.ping_interval_seconds
            && self.pong_timeout_seconds.is_some()
            && self.pong_timeout_seconds == other.pong_timeout_seconds
            && self.load_profile == other.load_profile
    }
}

impl Policy {
    fn read(path: &Path) -> Result<Self, String> {
        serde_json::from_slice::<Self>(&read_local_input(path)?).map_err(|e| {
            format!(
                "invalid threshold policy at line {}, column {}",
                e.line(),
                e.column()
            )
        })
    }

    fn validate(&self) -> Result<(), String> {
        if self.min_connected.is_none()
            && self.max_errors.is_none()
            && self.max_ping_p95_ms.is_none()
            && self.max_ping_p95_increase_pct.is_none()
        {
            return Err("specify at least one threshold".into());
        }
        if [self.max_ping_p95_ms, self.max_ping_p95_increase_pct]
            .into_iter()
            .flatten()
            .any(|n| !n.is_finite() || n < 0.0)
        {
            return Err("thresholds must be finite nonnegative numbers".into());
        }
        Ok(())
    }

    pub(crate) fn for_archive(path: &Path) -> Result<Self, String> {
        let policy = Self::read(path)?;
        policy.validate()?;
        if policy.max_ping_p95_increase_pct.is_some() {
            return Err("archive policies use absolute thresholds; compare two individual reports for a baseline gate".into());
        }
        Ok(policy)
    }

    pub(crate) fn absolute_failures(
        &self,
        interrupted: bool,
        connected: u64,
        errors: u128,
        ping_p95: Option<f64>,
    ) -> Vec<String> {
        let mut failures = Vec::new();
        if interrupted {
            failures.push("the run was interrupted".into());
        }
        if let Some(min) = self.min_connected
            && connected < min
        {
            failures.push(format!("connected {connected} < minimum {min}"));
        }
        if let Some(max) = self.max_errors
            && errors > u128::from(max)
        {
            failures.push(format!("errors {errors} > maximum {max}"));
        }
        if let Some(max) = self.max_ping_p95_ms {
            match ping_p95 {
                Some(p95) if p95 > max => {
                    failures.push(format!("Ping p95 {p95:.3} ms > maximum {max:.3} ms"));
                }
                None => failures.push("Ping p95 is unavailable (no samples)".into()),
                _ => {}
            }
        }
        failures
    }
}

impl Check {
    pub(crate) fn run(self) -> ExitCode {
        match self.evaluate() {
            Ok(failures) if failures.is_empty() => {
                println!("PASS: report meets all requested thresholds");
                ExitCode::SUCCESS
            }
            Ok(failures) => {
                for failure in failures {
                    eprintln!("FAIL: {failure}");
                }
                ExitCode::FAILURE
            }
            Err(error) => {
                eprintln!("wsGator check: {error}");
                ExitCode::from(2)
            }
        }
    }

    pub(crate) fn evaluate(&self) -> Result<Vec<String>, String> {
        let policy = if let Some(path) = &self.policy {
            Policy::read(path)?
        } else {
            Policy {
                min_connected: self.min_connected,
                max_errors: self.max_errors,
                max_ping_p95_ms: self.max_ping_p95_ms,
                max_ping_p95_increase_pct: self.max_ping_p95_increase_pct,
            }
        };
        policy.validate()?;
        if self.baseline.is_some() != policy.max_ping_p95_increase_pct.is_some() {
            return Err("a baseline and a maximum p95 increase must be specified together".into());
        }
        let report = Report::read(&self.report)?;
        let error_count = if policy.max_errors.is_some() {
            u128::from(
                report
                    .errors
                    .values()
                    .try_fold(0_u64, |sum, &n| sum.checked_add(n))
                    .ok_or("report error counts overflow")?,
            )
        } else {
            0
        };
        let ping = report.ping_p95();
        let mut failures =
            policy.absolute_failures(report.interrupted, report.connected, error_count, ping);
        if report.missed_send_slots > 0 {
            failures.push(format!(
                "planned load not achieved: {} missed send slots",
                report.missed_send_slots
            ));
        }
        if let (Some(baseline), Some(max)) = (&self.baseline, policy.max_ping_p95_increase_pct) {
            let baseline = Report::read(baseline).map_err(|e| format!("baseline: {e}"))?;
            if baseline.interrupted
                || baseline.connected != baseline.requested_connections
                || baseline.errors.values().any(|&count| count > 0)
                || !baseline.same_ping_settings(&report)
            {
                return Err(
                    "baseline must be a complete, error-free Ping/Pong run with matching settings"
                        .into(),
                );
            }
            let old = baseline
                .ping_p95()
                .filter(|x| *x > 0.0)
                .ok_or("baseline must have a positive Ping p95")?;
            if let Some(p95) = ping {
                let increase = ((p95 - old) / old) * 100.0;
                if increase - max > f64::EPSILON * 100.0 * (max / 100.0).max(1.0) {
                    failures.push(format!("Ping p95 {p95:.3} ms vs {old:.3} ms baseline: +{increase:.2}% > maximum +{max:.2}%"));
                }
            } else if policy.max_ping_p95_ms.is_none() {
                failures.push("Ping p95 is unavailable (no samples)".into());
            }
        }
        Ok(failures)
    }
}
