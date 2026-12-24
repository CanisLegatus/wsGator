use crate::config::{Config, parse_duration};
use serde::Serialize;
use std::{fmt, time::Duration};

#[derive(Debug, Clone)]
pub struct LoadProfile(Profile);

#[derive(Debug, Clone)]
enum Profile {
    Ramp(Duration),
    Steps(Vec<(u32, Duration)>),
    Scenario(Vec<Phase>),
}

impl std::str::FromStr for LoadProfile {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if let Some(ramp) = value.trim().strip_prefix("ramp:") {
            return Ok(Self(Profile::Ramp(parse_duration(ramp.trim())?)));
        }

        if let Some(value) = value.trim().strip_prefix("scenario:") {
            return parse_scenario(value).map(|phases| Self(Profile::Scenario(phases)));
        }
        let mut steps = Vec::new();
        let mut previous = 0;
        let mut total = Duration::ZERO;
        for step in value.split(',') {
            let (target, duration) = step.split_once('@').ok_or(
                "expected ramp:DURATION or CONNECTIONS@DURATION[,CONNECTIONS@DURATION...]",
            )?;
            let target: u32 = target.trim().parse().map_err(|_| "invalid step target")?;
            if target <= previous || target > 1_000_000 {
                return Err("step targets must increase and be between 1 and 1000000".into());
            }
            let duration = parse_duration(duration.trim())?;
            total += duration;
            if total > Duration::from_secs(7 * 24 * 3600) || steps.len() == 64 {
                return Err("a stepped profile supports up to 64 steps and 7 days total".into());
            }
            steps.push((target, duration));
            previous = target;
        }
        Ok(Self(Profile::Steps(steps)))
    }
}

impl fmt::Display for LoadProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Profile::Ramp(duration) => write!(f, "ramp:{}", humantime::format_duration(*duration)),
            Profile::Scenario(phases) => {
                f.write_str("scenario:")?;
                for (index, phase) in phases.iter().enumerate() {
                    if index != 0 {
                        f.write_str(",")?;
                    }
                    write!(
                        f,
                        "{}:{}@{}:{}",
                        phase.kind,
                        phase.target,
                        humantime::format_duration(phase.duration),
                        phase.traffic.unwrap()
                    )?;
                }
                Ok(())
            }
            Profile::Steps(steps) => {
                for (index, (target, duration)) in steps.iter().enumerate() {
                    if index > 0 {
                        write!(f, ",")?;
                    }
                    write!(f, "{target}@{}", humantime::format_duration(*duration))?;
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Traffic {
    Silent,
    Ping {
        interval: Duration,
        timeout: Duration,
    },
    Flood(u32),
}

impl fmt::Display for Traffic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Silent => f.write_str("silent"),
            Self::Ping { interval, timeout } => write!(
                f,
                "ping/{}/{}",
                humantime::format_duration(*interval),
                humantime::format_duration(*timeout)
            ),
            Self::Flood(rate) => write!(f, "flood/{rate}"),
        }
    }
}

fn parse_scenario(value: &str) -> Result<Vec<Phase>, String> {
    let mut phases = Vec::new();
    let mut start = Duration::ZERO;
    let mut previous = 0u32;
    let mut admissions = 0u32;
    for row in value.split(',') {
        let parts: Vec<_> = row.trim().split(':').collect();
        let [kind, workload, traffic] = parts.as_slice() else {
            return Err("Use hold:200@20s:ping/1s/5s or ramp:400@40s:flood/50".into());
        };
        let kind = match *kind {
            "hold" => PhaseKind::Hold,
            "ramp" => PhaseKind::Ramp,
            _ => return Err("Scenario phase must be hold or ramp".into()),
        };
        let (target, duration) = workload.split_once('@').ok_or("Use connections@duration")?;
        let target = target
            .parse::<u32>()
            .map_err(|_| "Invalid connection target")?;
        let duration = parse_duration(duration)?;
        if kind == PhaseKind::Ramp && previous == target {
            return Err("A ramp must change the connection target".into());
        }
        let traffic = match traffic.split('/').collect::<Vec<_>>().as_slice() {
            ["silent"] => Traffic::Silent,
            ["ping"] => Traffic::Ping {
                interval: Duration::from_secs(1),
                timeout: Duration::from_secs(5),
            },
            ["ping", interval, timeout] => Traffic::Ping {
                interval: parse_duration(interval)?,
                timeout: parse_duration(timeout)?,
            },
            ["flood", rate] => Traffic::Flood(
                rate.parse::<u32>()
                    .ok()
                    .filter(|n| (1..=1_000_000).contains(n))
                    .ok_or("Flood rate must be 1 to 1000000")?,
            ),
            _ => return Err("Use silent, ping/INTERVAL/TIMEOUT or flood/RATE".into()),
        };
        admissions = admissions.saturating_add(target.saturating_sub(previous));
        if admissions > 1_000_000
            || start + duration > Duration::from_secs(7 * 86400)
            || phases.len() == 64
        {
            return Err(
                "Scenario limit is 64 phases, 7 days and 1000000 total connection slots".into(),
            );
        }
        phases.push(Phase {
            kind,
            start,
            duration,
            target,
            from: previous,
            traffic: Some(traffic),
        });
        start += duration;
        previous = target;
    }
    if admissions == 0 {
        return Err("Scenario must open at least one connection".into());
    }
    Ok(phases)
}

impl LoadProfile {
    pub(crate) fn scenario(&self) -> Option<&[Phase]> {
        match &self.0 {
            Profile::Scenario(phases) => Some(phases),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhaseKind {
    Ramp,
    Hold,
    Step,
    Drain,
}

impl fmt::Display for PhaseKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ramp => "ramp",
            Self::Hold => "hold",
            Self::Step => "step",
            Self::Drain => "drain",
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Phase {
    pub kind: PhaseKind,
    pub start: Duration,
    pub duration: Duration,
    pub target: u32,
    pub from: u32,
    pub traffic: Option<Traffic>,
}

impl Phase {
    pub fn end(self) -> Duration {
        self.start + self.duration
    }

    pub fn admission_time(self, slots: u32) -> Duration {
        if self.kind == PhaseKind::Ramp {
            // Client zero starts immediately. The final slot precedes the hold boundary.
            let progressed = if self.target > self.from {
                slots.saturating_sub(self.from)
            } else {
                self.from.saturating_sub(slots)
            };
            let nanos = self.duration.as_nanos() * u128::from(progressed)
                / u128::from(self.target.abs_diff(self.from));
            return self.start + Duration::from_nanos(nanos as u64);
        }
        self.start
    }
}

pub(crate) struct LoadPlan {
    pub phases: Vec<Phase>,
    pub duration: Duration,
    pub connections: u32,
}

impl LoadPlan {
    pub fn new(config: &Config) -> Self {
        let mut plan = Self {
            phases: Vec::new(),
            duration: Duration::ZERO,
            connections: config.connections,
        };
        match config.load_profile.as_ref().map(|profile| &profile.0) {
            None => plan.duration = config.duration,
            Some(Profile::Ramp(ramp)) => {
                plan.push(PhaseKind::Ramp, *ramp, config.connections);
                plan.push(PhaseKind::Hold, config.duration, config.connections);
            }
            Some(Profile::Scenario(phases)) => {
                plan.duration = phases.last().unwrap().end();
                plan.connections = phases
                    .iter()
                    .map(|phase| phase.target.saturating_sub(phase.from))
                    .sum();
                plan.phases.clone_from(phases);
            }
            Some(Profile::Steps(steps)) => {
                for &(target, duration) in steps {
                    plan.push(PhaseKind::Step, duration, target);
                }
            }
        }
        plan
    }

    pub fn peak(&self) -> u32 {
        self.phases
            .iter()
            .map(|phase| phase.target)
            .max()
            .unwrap_or(self.connections)
    }
    fn push(&mut self, kind: PhaseKind, duration: Duration, target: u32) {
        self.phases.push(Phase {
            kind,
            start: self.duration,
            duration,
            target,
            from: self.phases.last().map_or(0, |p| p.target),
            traffic: None,
        });
        self.duration += duration;
        self.connections = target;
    }
}
