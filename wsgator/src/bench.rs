//! This fixture always owns both endpoints. No external address, scripts, or payload input.
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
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
    mode: Input,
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
pub(crate) enum Input {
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
    #[command(skip)]
    Prepared { plan: Plan },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Shape {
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
pub(crate) struct Plan {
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
pub(crate) enum Verdict {
    Pass,
    LoadNotReached,
    FixtureError,
    Interrupted,
    PlaybackError,
}

#[derive(Clone, Default, Debug, Serialize)]
pub(crate) struct Sample {
    pub(crate) end_ms: u64,
    pub(crate) target_msg_per_sec: u8,
    pub(crate) scheduled: u32,
    pub(crate) sent: u32,
    pub(crate) echoed: u32,
    pub(crate) missed: u32,
    pub(crate) mean_rtt_ms: Option<f64>,
    pub(crate) complete: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct Drift {
    pub(crate) early_mean_rtt_ms: f64,
    pub(crate) late_mean_rtt_ms: f64,
    pub(crate) delta_ms: f64,
    pub(crate) early_echo_msg_per_sec: f64,
    pub(crate) late_echo_msg_per_sec: f64,
}

#[derive(Debug, Serialize)]
pub(crate) struct Report {
    pub(crate) schema_version: u8,
    pub(crate) scope: &'static str,
    pub(crate) verdict: Verdict,
    pub(crate) audio_started: bool,
    pub(crate) missed: u64,
    pub(crate) recovery_confirmed_at_ms: Option<u64>,
    pub(crate) fixture_drop_observed: bool,
    pub(crate) reconnected_at_ms: Option<u64>,
    pub(crate) reconnect_elapsed_ms: Option<u64>,
    pub(crate) fixture_errors: u32,
    pub(crate) completed_windows: usize,
    pub(crate) drift: Option<Drift>,
    plan: Plan,
    pub(crate) windows: Vec<Sample>,
}

/// Latest window and elapsed time on the same timeline as paced traffic.
#[derive(Clone, Default, Debug)]
pub(crate) struct Update {
    pub(crate) elapsed_ms: u64,
    pub(crate) duration_ms: u64,
    pub(crate) sample: Option<Sample>,
    pub(crate) bass_percent: Option<u8>,
    pub(crate) audio_started: bool,
}

impl Report {
    pub(crate) fn replay_input(&self) -> Input {
        Input::Prepared {
            plan: self.plan.clone(),
        }
    }
    pub(crate) fn save_plan(&self, path: &std::path::Path) -> Result<(), String> {
        save_plan(&self.plan, path)
    }

    pub(crate) fn bass_levels(&self) -> Option<&[u8]> {
        self.plan.bass_percent.as_deref()
    }
}

fn save_plan(plan: &Plan, path: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(plan).map_err(|e| e.to_string())?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(&bytes))
        .map_err(|e| format!("cannot write new replay file: {e}"))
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
        Self::with_first_echo_delay(Duration::ZERO).await
    }

    async fn with_first_echo_delay(first_delay: Duration) -> Result<Self, String> {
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
                let mut first_delay = first_delay;
                while let Some(Ok(message)) = socket.next().await {
                    match message {
                        Message::Binary(b) if b.as_ref() == [0] => {
                            let _ = timeout(IO, socket.send(Message::Close(None))).await;
                            break;
                        }
                        Message::Binary(b) if b.len() == 4 => {
                            if !first_delay.is_zero() {
                                tokio::time::sleep(std::mem::take(&mut first_delay)).await;
                            }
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

#[derive(Debug)]
enum Echo {
    Confirmed(f64),
    MissedSend,
    FixtureFault,
}

async fn echo(socket: &mut Socket, token: u32, expires: Instant, sent: &mut bool) -> Echo {
    let bytes = token.to_le_bytes();
    let at = Instant::now();
    if at >= expires {
        return Echo::MissedSend;
    }
    match tokio::time::timeout_at(expires, socket.send(Message::Binary(bytes.to_vec().into())))
        .await
    {
        Ok(Ok(())) => *sent = true,
        Ok(Err(_)) => return Echo::FixtureFault,
        Err(_) => return Echo::MissedSend,
    }
    // Read within the ordinary bounded fixture I/O deadline, not the end of
    // this write slot. Slow echoes can make later slots expire; they never
    // cause catch-up sends. Ignore an older echo after an earlier read timed out.
    let response = timeout(IO, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Binary(b))) if b.len() == 4 => {
                    let got = u32::from_le_bytes(b.as_ref().try_into().unwrap());
                    if got == token {
                        return Some(at.elapsed().as_secs_f64() * 1000.0);
                    }
                    if got > token {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    })
    .await;
    match response {
        Ok(Some(rtt)) => Echo::Confirmed(rtt),
        _ => Echo::FixtureFault,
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
    stop: &CancellationToken,
    output: (bool, Option<&watch::Sender<Update>>),
) -> Report {
    let (quiet, updates) = output;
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
    let duration_ms = r.plan.target_msg_per_sec.len() as u64 * MS;
    if let Some(tx) = updates {
        tx.send_replace(Update {
            duration_ms,
            audio_started,
            ..Update::default()
        });
    }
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
                    _ = stop.cancelled() => { r.verdict = Verdict::Interrupted; r.windows.push(w); break 'run; }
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
                _ = stop.cancelled() => {
                    r.verdict = Verdict::Interrupted;
                    w.sent += u32::from(sent);
                    r.windows.push(w);
                    break 'run;
                }
                result = echo(&mut socket, token, expires, &mut sent) => result,
            };
            token += 1;
            w.sent += u32::from(sent);
            match outcome {
                Echo::Confirmed(t) => {
                    w.echoed += 1;
                    rtt += t;
                }
                Echo::FixtureFault => r.fixture_errors += 1,
                Echo::MissedSend => {}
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
        if let Some(tx) = updates {
            tx.send_replace(Update {
                elapsed_ms: w.end_ms,
                duration_ms,
                sample: Some(w.clone()),
                bass_percent: r.plan.bass_percent.as_ref().map(|b| b[i]),
                audio_started,
            });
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

/// Run the same owned-loopback simulator used by the CLI without terminal I/O.
pub(crate) async fn interactive(
    input: Input,
    stop: CancellationToken,
    updates: watch::Sender<Update>,
) -> Result<Report, String> {
    run_input(input, stop, Some(updates), true, None).await
}

async fn run_input(
    input: Input,
    stop: CancellationToken,
    updates: Option<watch::Sender<Update>>,
    quiet: bool,
    export: Option<PathBuf>,
) -> Result<Report, String> {
    if stop.is_cancelled() {
        return Err("interrupted".into());
    }
    let preparation_stop = stop.clone();
    let mut source = tokio::task::spawn_blocking(move || -> Result<_, String> {
        if let Input::Profile {
            seconds: Some(n), ..
        } = &input
            && !(4..=120).contains(n)
        {
            return Err("duration must be from 4 to 120 seconds".into());
        }
        let mut track_bytes = None;
        let plan = match input {
            Input::Profile { shape, seconds } => Plan::profile(
                shape,
                seconds.unwrap_or(if matches!(shape, Shape::Soak) { 60 } else { 12 }),
            ),
            Input::Music { wav, no_audio } => {
                let (plan, bytes) = audio::read_wav(&wav, &preparation_stop)?;
                if !no_audio {
                    track_bytes = Some(bytes);
                }
                plan
            }
            Input::Prepared { plan } => plan,
            Input::Replay { plan } => serde_json::from_slice(&read_local(&plan, 32768)?)
                .map_err(|_| "invalid local plan JSON")?,
        };
        plan.validate()?;
        if preparation_stop.is_cancelled() {
            return Err("interrupted".into());
        }
        if let Some(path) = export {
            save_plan(&plan, &path)?;
        }
        Ok((plan, track_bytes))
    });
    let (plan, track_bytes) = tokio::select! {
        biased;
        _ = stop.cancelled() => {
            source.abort();
            // Already-running blocking decoders observe this token between
            // windows; do not make room for a second run until the first exits.
            let _ = (&mut source).await;
            return Err("interrupted".into());
        }
        value = &mut source => value.map_err(|e| format!("prepare task: {e}"))??,
    };
    let fixture = Fixture::start().await?;
    let socket = tokio::select! {
        biased;
        _ = stop.cancelled() => return Err("interrupted".into()),
        result = timeout(IO, fixture.connect()) => result
            .map_err(|_| "local fixture handshake timed out")?
            .map_err(|_| "local fixture handshake failed")?,
    };
    let mut player = None;
    let start = if let Some(bytes) = track_bytes {
        let result = tokio::select! {
            biased;
            _ = stop.cancelled() => return Err("interrupted".into()),
            result = audio::Player::start(bytes) => result,
        };
        let (handle, start) = result?;
        player = Some(handle);
        start
    } else {
        Instant::now()
    };
    let mut r = run_plan(
        plan,
        &fixture,
        socket,
        start,
        player.is_some(),
        &stop,
        (quiet, updates.as_ref()),
    )
    .await;
    if let Some(mut player) = player {
        if r.verdict == Verdict::Interrupted || stop.is_cancelled() {
            let _ = player.finish(true).await;
            r.verdict = Verdict::Interrupted;
        } else {
            tokio::select! {
                biased;
                _ = stop.cancelled() => {
                    let _ = player.finish(true).await;
                    r.verdict = Verdict::Interrupted;
                }
                ok = player.finish(false) => if !ok { r.verdict = Verdict::PlaybackError; }
            }
        }
    }
    Ok(r)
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
        let stop = CancellationToken::new();
        let token = stop.clone();
        let signal = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                token.cancel();
            }
        });
        let result = run_input(self.mode, stop.clone(), None, self.quiet, self.save_plan).await;
        signal.abort();
        let r = match result {
            Err(_) if stop.is_cancelled() => return Ok(ExitCode::from(130)),
            result => result?,
        };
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
            &CancellationToken::new(),
            (true, None),
        )
        .await;
        assert_eq!(r.verdict, Verdict::LoadNotReached);
        assert_eq!(r.missed, 10);
        assert!(r.windows.iter().all(|w| w.sent == 0));
    }

    #[tokio::test]
    async fn a_bounded_late_echo_does_not_poison_later_slots() {
        let fixture = Fixture::with_first_echo_delay(Duration::from_millis(100))
            .await
            .unwrap();
        let mut socket = fixture.connect().await.unwrap();
        let mut sent = false;
        let result = echo(
            &mut socket,
            1,
            Instant::now() + Duration::from_millis(90),
            &mut sent,
        )
        .await;
        assert!(sent);
        assert!(matches!(result, Echo::Confirmed(ms) if ms >= 90.0));

        let fixture = Fixture::with_first_echo_delay(IO + Duration::from_millis(65))
            .await
            .unwrap();
        let mut socket = fixture.connect().await.unwrap();
        let mut sent = false;
        let result = echo(&mut socket, 1, Instant::now() + IO, &mut sent).await;
        assert!(sent && matches!(result, Echo::FixtureFault));
        let result = echo(&mut socket, 2, Instant::now() + IO, &mut sent).await;
        assert!(matches!(result, Echo::Confirmed(_)));
    }

    #[tokio::test]
    async fn cancellation_before_prepare_never_reads_or_starts_the_player() {
        let stop = CancellationToken::new();
        stop.cancel();
        let (progress, _) = watch::channel(Update::default());
        let res = interactive(
            Input::Music {
                wav: PathBuf::from("nonexistent-cancelled-demo.wav"),
                no_audio: false,
            },
            stop,
            progress,
        )
        .await;
        assert_eq!(res.unwrap_err(), "interrupted");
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
