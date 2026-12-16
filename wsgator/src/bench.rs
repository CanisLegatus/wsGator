//! This fixture always owns both endpoints. No external address, scripts, or payload input.
mod audio;

use clap::{Parser, Subcommand, ValueEnum};
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{Instant, sleep_until, timeout},
};
use tokio_tungstenite::{WebSocketStream, accept_async, client_async, tungstenite::Message};

const MS: u64 = 250;
const TICK: Duration = Duration::from_millis(MS);
const LIMIT: u8 = 20;
const WINDOWS: usize = 480;
const IO: Duration = Duration::from_millis(300);
type Socket = WebSocketStream<TcpStream>;

#[derive(Debug, Parser)]
#[command(about = "Run a bounded benchmark on the built-in loopback fixture")]
pub(super) struct Bench {
    #[command(subcommand)]
    mode: Mode,
    /// Write the report to stdout as JSON (chart remains on stderr)
    #[arg(long, global = true)]
    json: bool,
    /// Hide the live chart
    #[arg(long, global = true)]
    quiet: bool,
    /// Save a new plan for offline replay without the source track
    #[arg(long, global = true)]
    save_plan: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum Mode {
    /// Run a built-in rate profile
    Profile {
        #[arg(value_enum)]
        shape: Shape,
        /// Run length; default 60s for soak, otherwise 12s
        #[arg(long, value_parser = clap::value_parser!(u16).range(4..=120))]
        seconds: Option<u16>,
    },
    /// Control the rate using the bass of a local 16-bit PCM WAV file
    Music {
        wav: PathBuf,
        /// Analyze and replay the bass curve without a player or audio device
        #[arg(long)]
        no_audio: bool,
    },
    /// Repeat a saved local plan without playing audio
    Replay { plan: PathBuf },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Shape {
    Flat,
    Ramp,
    Steps,
    PeakRecovery,
    Wave,
    Log,
    Exp,
    Soak,
    Reconnect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    version: u8,
    window_ms: u64,
    target_msg_per_sec: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bass_percent: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fixture_drop_window: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery_starts_window: Option<usize>,
    #[serde(default)]
    soak: bool,
}

impl Plan {
    fn new(target_msg_per_sec: Vec<u8>) -> Self {
        Self {
            version: 1,
            window_ms: MS,
            target_msg_per_sec,
            bass_percent: None,
            fixture_drop_window: None,
            recovery_starts_window: None,
            soak: false,
        }
    }
    fn profile(shape: Shape, seconds: u16) -> Self {
        let n = usize::from(seconds) * 4;
        let mut plan = Self::new(
            (0..n)
                .map(|w| {
                    let t = w as f64 / (n - 1) as f64;
                    let unit = match shape {
                        Shape::Flat | Shape::Soak | Shape::Reconnect => 0.5,
                        Shape::Ramp => 1.0 - (2.0 * t - 1.0).abs(),
                        Shape::Steps => [0.0, 0.375, 0.75, 1.0, 0.75, 0.375, 0.0][w * 7 / n],
                        Shape::PeakRecovery => f64::from(w >= n / 3 && w < n / 2),
                        Shape::Wave => (1.0 - (t * 2.0 * std::f64::consts::TAU).cos()) / 2.0,
                        Shape::Log => (1.0 + 9.0 * t).ln() / 10.0_f64.ln(),
                        Shape::Exp => ((t * 4.0).exp() - 1.0) / (4.0_f64.exp() - 1.0),
                    };
                    4 + (unit * f64::from(LIMIT - 4)).round() as u8
                })
                .collect(),
        );
        match shape {
            Shape::PeakRecovery => plan.recovery_starts_window = Some(n / 2),
            Shape::Reconnect => plan.fixture_drop_window = Some(n / 2),
            Shape::Soak => plan.soak = true,
            _ => {}
        }
        plan
    }
    fn validate(&self) -> Result<(), String> {
        let n = self.target_msg_per_sec.len();
        if self.version != 1
            || self.window_ms != MS
            || !(1..=WINDOWS).contains(&n)
            || self.target_msg_per_sec.iter().any(|&r| r > LIMIT)
            || self
                .bass_percent
                .as_ref()
                .is_some_and(|b| b.len() != n || b.iter().any(|&x| x > 100))
            || [self.fixture_drop_window, self.recovery_starts_window]
                .into_iter()
                .flatten()
                .any(|i| i < 2 || i >= n.saturating_sub(1))
            || (self.soak && n < 120)
        {
            return Err(
                "invalid or out-of-bounds benchmark plan (soak requires at least 30s)".into(),
            );
        }
        Ok(())
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Pass,
    LoadNotReached,
    FixtureError,
    Interrupted,
    PlaybackError,
}

#[derive(Default, Debug, Serialize)]
struct Sample {
    end_ms: u64,
    target_msg_per_sec: u8,
    scheduled: u32,
    sent: u32,
    echoed: u32,
    missed: u32,
    mean_rtt_ms: Option<f64>,
    complete: bool,
}

#[derive(Debug, Serialize)]
struct Drift {
    early_mean_rtt_ms: f64,
    late_mean_rtt_ms: f64,
    delta_ms: f64,
    early_echo_msg_per_sec: f64,
    late_echo_msg_per_sec: f64,
}

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u8,
    scope: &'static str,
    verdict: Verdict,
    audio_started: bool,
    missed: u64,
    recovery_confirmed_at_ms: Option<u64>,
    fixture_drop_observed: bool,
    reconnected_at_ms: Option<u64>,
    reconnect_elapsed_ms: Option<u64>,
    fixture_errors: u32,
    completed_windows: usize,
    drift: Option<Drift>,
    plan: Plan,
    windows: Vec<Sample>,
}

fn read_local(path: &std::path::Path, cap: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let meta = path
        .metadata()
        .map_err(|e| format!("cannot read local file: {e}"))?;
    if !meta.is_file() || meta.len() > cap as u64 {
        return Err(format!(
            "expected a regular file no larger than {cap} bytes"
        ));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open local file: {e}"))?;
    let mut buffer = Vec::new();
    file.take(cap as u64 + 1)
        .read_to_end(&mut buffer)
        .map_err(|e| e.to_string())?;
    if buffer.len() > cap {
        return Err("local file exceeds limit".into());
    }
    Ok(buffer)
}

struct Fixture {
    address: SocketAddrV4,
    owned: tokio::task::JoinHandle<()>,
}

impl Fixture {
    async fn start() -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|e| e.to_string())?;
        let address = SocketAddrV4::new(
            Ipv4Addr::LOCALHOST,
            listener.local_addr().map_err(|e| e.to_string())?.port(),
        );
        let owned = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if stream.set_nodelay(true).is_err() {
                    continue;
                }
                let Ok(Ok(mut socket)) = timeout(IO, accept_async(stream)).await else {
                    continue;
                };
                while let Some(Ok(message)) = socket.next().await {
                    match message {
                        Message::Binary(b) if b.as_ref() == [0] => {
                            let _ = timeout(IO, socket.send(Message::Close(None))).await;
                            break;
                        }
                        Message::Binary(b) if b.len() == 4 => {
                            if !matches!(
                                timeout(IO, socket.send(Message::Binary(b))).await,
                                Ok(Ok(()))
                            ) {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
            }
        });
        Ok(Self { address, owned })
    }

    async fn connect(&self) -> Result<Socket, ()> {
        let stream = TcpStream::connect(self.address).await.map_err(|_| ())?;
        stream.set_nodelay(true).map_err(|_| ())?;
        let url = format!("ws://{}", self.address);
        client_async(url, stream)
            .await
            .map(|(socket, _)| socket)
            .map_err(|_| ())
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.owned.abort();
    }
}

async fn echo(socket: &mut Socket, token: u32, sent: &mut bool) -> Result<f64, ()> {
    let bytes = token.to_le_bytes();
    let at = Instant::now();
    socket
        .send(Message::Binary(bytes.to_vec().into()))
        .await
        .map_err(|_| ())?;
    *sent = true;
    match socket.next().await {
        Some(Ok(Message::Binary(b))) if b.as_ref() == bytes => {
            Ok(at.elapsed().as_secs_f64() * 1000.0)
        }
        _ => Err(()),
    }
}
async fn force_drop(socket: &mut Socket) -> Result<(), ()> {
    socket
        .send(Message::Binary(vec![0].into()))
        .await
        .map_err(|_| ())?;
    matches!(socket.next().await, Some(Ok(Message::Close(_))))
        .then_some(())
        .ok_or(())
}
fn live(w: &Sample, bass: Option<u8>) {
    if let Some(b) = bass {
        eprint!("bass {b:>3}%  ");
    }
    let actual = w.sent * 4;
    eprintln!(
        "{:>6.2}s  plan {:>2} {:20}  sent {:>2} {:20} msg/s (window)  missed {}",
        w.end_ms as f64 / 1000.0,
        w.target_msg_per_sec,
        "#".repeat(w.target_msg_per_sec.into()),
        actual,
        "#".repeat(actual as usize),
        w.missed
    );
}

async fn run_plan(
    plan: Plan,
    fixture: &Fixture,
    mut socket: Socket,
    start: Instant,
    audio_started: bool,
    quiet: bool,
) -> Report {
    let mut r = Report {
        schema_version: 1,
        scope: "built-in-loopback-only",
        verdict: Verdict::Pass,
        audio_started,
        missed: 0,
        recovery_confirmed_at_ms: None,
        fixture_drop_observed: false,
        reconnected_at_ms: None,
        reconnect_elapsed_ms: None,
        fixture_errors: 0,
        completed_windows: 0,
        drift: None,
        plan,
        windows: Vec::new(),
    };
    let mut cancel = std::pin::pin!(tokio::signal::ctrl_c());
    let mut healthy = 0;
    let mut fractional = 0;
    let mut token = 0;
    let mut last_send: Option<Instant> = None;
    'run: for (i, &rate) in r.plan.target_msg_per_sec.iter().enumerate() {
        let begins = start + TICK * i as u32;
        let ends = begins + TICK;
        let total = u32::from(rate) + fractional;
        let scheduled = total / 4;
        fractional = total % 4;
        let mut w = Sample {
            end_ms: (i as u64 + 1) * MS,
            target_msg_per_sec: rate,
            scheduled,
            ..Sample::default()
        };
        let mut rtt = 0.0;
        macro_rules! select_cancel {
            ($future:expr) => {
                tokio::select! {
                    biased;
                    _ = &mut cancel => { r.verdict = Verdict::Interrupted; r.windows.push(w); break 'run; }
                    result = $future => result,
                }
            };
        }

        if r.plan.fixture_drop_window == Some(i) {
            let at = Instant::now();
            let drop_observed = select_cancel!(timeout(IO, force_drop(&mut socket)));
            r.fixture_drop_observed = matches!(drop_observed, Ok(Ok(())));
            if !r.fixture_drop_observed {
                r.fixture_errors += 1;
                break;
            }
            drop(socket);
            socket = match select_cancel!(timeout(IO, fixture.connect())) {
                Ok(Ok(s)) => s,
                _ => {
                    r.fixture_errors += 1;
                    break;
                }
            };
            r.reconnect_elapsed_ms = Some(at.elapsed().as_millis() as u64);
            r.reconnected_at_ms = Some(start.elapsed().as_millis() as u64);
        }

        for slot in 0..scheduled {
            // Use each complete fixed subdivision, allowing normal timer
            // jitter without turning overdue slots into an IO queue.
            let spacing = TICK / scheduled;
            let at = begins + spacing * slot;
            let expires = (at + spacing).min(ends);
            let next_allowed =
                last_send.map_or(at, |last| at.max(last + Duration::from_millis(40)));
            if next_allowed >= expires {
                continue;
            }
            select_cancel!(sleep_until(next_allowed));
            let now = Instant::now();
            if now >= expires {
                continue;
            }
            last_send = Some(now);
            let mut sent = false;
            let outcome = tokio::select! {
                biased;
                _ = &mut cancel => {
                    r.verdict = Verdict::Interrupted;
                    w.sent += u32::from(sent);
                    r.windows.push(w);
                    break 'run;
                }
                result = timeout(expires.saturating_duration_since(Instant::now()), echo(&mut socket, token, &mut sent)) => result,
            };
            token += 1;
            w.sent += u32::from(sent);
            match outcome {
                Ok(Ok(t)) => {
                    w.echoed += 1;
                    rtt += t;
                }
                Ok(Err(())) => {
                    r.fixture_errors += 1;
                }
                Err(_) if sent => {
                    r.fixture_errors += 1;
                }
                Err(_) => {}
            }
        }
        select_cancel!(sleep_until(ends));
        w.complete = true;
        w.missed = w.scheduled - w.sent;
        r.missed += u64::from(w.missed);
        w.mean_rtt_ms = (w.echoed > 0).then(|| rtt / f64::from(w.echoed));
        r.completed_windows += 1;
        if r.plan.recovery_starts_window.is_some_and(|x| i >= x)
            && r.recovery_confirmed_at_ms.is_none()
        {
            if w.scheduled > 0 && w.scheduled == w.echoed {
                healthy += 1;
                if healthy == 2 {
                    r.recovery_confirmed_at_ms = Some(w.end_ms);
                }
            } else {
                healthy = 0;
            }
        }
        if !quiet {
            live(&w, r.plan.bass_percent.as_ref().map(|b| b[i]));
        }
        r.windows.push(w);
    }
    if r.verdict != Verdict::Interrupted {
        r.verdict = if r.fixture_errors > 0 {
            Verdict::FixtureError
        } else if r.missed > 0
            || r.completed_windows != r.plan.target_msg_per_sec.len()
            || (r.plan.recovery_starts_window.is_some() && r.recovery_confirmed_at_ms.is_none())
        {
            Verdict::LoadNotReached
        } else {
            Verdict::Pass
        };
    }
    if r.plan.soak && r.verdict == Verdict::Pass {
        let count = r.windows.len() / 4;
        let stats = |w: &[Sample]| {
            let n = w.iter().map(|x| x.echoed).sum::<u32>();
            (n > 0).then(|| {
                (
                    w.iter()
                        .map(|x| f64::from(x.echoed) * x.mean_rtt_ms.unwrap_or_default())
                        .sum::<f64>()
                        / f64::from(n),
                    f64::from(n) * 4.0 / w.len() as f64,
                )
            })
        };
        if let (Some(a), Some(b)) = (
            stats(&r.windows[..count]),
            stats(&r.windows[r.windows.len() - count..]),
        ) {
            r.drift = Some(Drift {
                early_mean_rtt_ms: a.0,
                late_mean_rtt_ms: b.0,
                delta_ms: b.0 - a.0,
                early_echo_msg_per_sec: a.1,
                late_echo_msg_per_sec: b.1,
            });
        }
    }
    r
}

impl Bench {
    pub(super) async fn execute(self) -> ExitCode {
        match self.run().await {
            Ok(code) => code,
            Err(error) => {
                eprintln!("wsGator bench: {error}");
                ExitCode::from(2)
            }
        }
    }
    async fn run(self) -> Result<ExitCode, String> {
        let mut track_bytes = None;
        let plan = match self.mode {
            Mode::Profile { shape, seconds } => Plan::profile(
                shape,
                seconds.unwrap_or(if matches!(shape, Shape::Soak) { 60 } else { 12 }),
            ),
            Mode::Music { wav, no_audio } => {
                let (plan, bytes) = audio::read_wav(&wav)?;
                if !no_audio {
                    track_bytes = Some(bytes);
                }
                plan
            }
            Mode::Replay { plan } => serde_json::from_slice(&read_local(&plan, 32768)?)
                .map_err(|_| "invalid local plan JSON")?,
        };
        plan.validate()?;
        if let Some(path) = self.save_plan {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .map_err(|e| format!("cannot save new replay file: {e}"))?;
            file.write_all(&serde_json::to_vec_pretty(&plan).map_err(|e| e.to_string())?)
                .map_err(|e| format!("cannot write replay: {e}"))?;
        }
        let fixture = Fixture::start().await?;
        let socket = timeout(IO, fixture.connect())
            .await
            .map_err(|_| "local fixture handshake timed out")?
            .map_err(|_| "local fixture handshake failed")?;
        let mut player = None;
        let start = if let Some(bytes) = track_bytes {
            let result = tokio::select! {
                biased;
                _ = tokio::signal::ctrl_c() => return Ok(ExitCode::from(130)),
                result = audio::Player::start(bytes) => result,
            };
            let (handle, start) = result?;
            player = Some(handle);
            start
        } else {
            Instant::now()
        };
        let mut r = run_plan(plan, &fixture, socket, start, player.is_some(), self.quiet).await;
        if let Some(mut player) = player
            && !player.finish(r.verdict == Verdict::Interrupted).await
        {
            r.verdict = Verdict::PlaybackError;
        }
        if self.json {
            println!("{}", serde_json::to_string(&r).map_err(|e| e.to_string())?);
        } else {
            println!(
                "{:?}: {} of {} windows, {} missed, {} fixture errors ({})",
                r.verdict,
                r.completed_windows,
                r.plan.target_msg_per_sec.len(),
                r.missed,
                r.fixture_errors,
                r.scope
            );
            if let Some(d) = r.drift {
                println!(
                    "Loopback RTT: {:.3}ms early / {:.3}ms late ({:+.3}ms)",
                    d.early_mean_rtt_ms, d.late_mean_rtt_ms, d.delta_ms
                );
            }
            if let Some(ms) = r.reconnect_elapsed_ms {
                println!("New local socket ready after {ms}ms");
            }
            if let Some(ms) = r.recovery_confirmed_at_ms {
                println!("Two healthy windows complete at {ms}ms");
            }
        }
        Ok(match r.verdict {
            Verdict::Pass => ExitCode::SUCCESS,
            Verdict::Interrupted => ExitCode::from(130),
            _ => ExitCode::from(1),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_have_expected_relation_to_timeline() {
        let v = |s| Plan::profile(s, 12).target_msg_per_sec;
        let increasing = |p: &[u8]| p.windows(2).all(|p| p[0] <= p[1]);
        let decreasing = |p: &[u8]| p.windows(2).all(|p| p[0] >= p[1]);
        let r = v(Shape::Ramp);
        assert!(increasing(&r[..24]) && decreasing(&r[24..]));
        let s = v(Shape::Steps);
        assert!(increasing(&s[..24]) && decreasing(&s[24..]));
        assert!(s.windows(2).any(|p| p[0] == p[1]));
        let w = v(Shape::Wave);
        assert!(w[12] > w[24] && w[36] > w[24]);
        assert!(v(Shape::Log)[12] > v(Shape::Exp)[12]);
        let p = Plan::profile(Shape::PeakRecovery, 12);
        assert!(
            p.target_msg_per_sec[p.recovery_starts_window.unwrap() - 1]
                > p.target_msg_per_sec[p.recovery_starts_window.unwrap()]
        );
    }

    #[tokio::test]
    async fn stale_windows_drop_all_slots_instead_of_catching_up() {
        let f = Fixture::start().await.unwrap();
        let s = f.connect().await.unwrap();
        let plan = Plan::new(vec![20, 20, 0, 0]);
        let r = run_plan(
            plan,
            &f,
            s,
            Instant::now() - Duration::from_secs(2),
            false,
            true,
        )
        .await;
        assert_eq!(r.verdict, Verdict::LoadNotReached);
        assert_eq!(r.missed, 10);
        assert!(r.windows.iter().all(|w| w.sent == 0));
    }

    #[test]
    fn plan_limits_and_no_target_field() {
        let mut p = Plan::new(vec![LIMIT; WINDOWS]);
        assert!(p.validate().is_ok());
        p.target_msg_per_sec[0] += 1;
        assert!(p.validate().is_err());
        p.target_msg_per_sec[0] = 0;
        p.target_msg_per_sec.push(0);
        assert!(p.validate().is_err());
        assert!(serde_json::from_str::<Plan>(
            r#"{ "version":1,"window_ms":250,"target_msg_per_sec":[1],"url":"ws://untrusted.invalid" }"#
        ).is_err());
    }
}
