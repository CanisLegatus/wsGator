use super::{LIMIT, Plan, WINDOWS, read_local};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{Instant, timeout},
};

const MAX_WAV: usize = 24 * 1024 * 1024;

pub(super) fn read_wav(
    path: &Path,
    stop: &tokio_util::sync::CancellationToken,
) -> Result<(Plan, Vec<u8>), String> {
    let bytes = read_local(path, MAX_WAV)?;
    let plan = analyze(&bytes, stop)?;
    Ok((plan, bytes))
}

fn analyze(bytes: &[u8], stop: &tokio_util::sync::CancellationToken) -> Result<Plan, String> {
    let invalid = || "expected mono/stereo 16-bit PCM WAV, 8–48 kHz, 0.25–120 seconds".to_string();
    let rd16 = |data: &[u8], i| data.get(i..i + 2).map(|p| u16::from_le_bytes([p[0], p[1]]));
    let rd32 = |data: &[u8], i| {
        data.get(i..i + 4)
            .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
    };
    if bytes.get(..4) != Some(b"RIFF")
        || bytes.get(8..12) != Some(b"WAVE")
        || rd32(bytes, 4).map(|n| n as u64 + 8) != Some(bytes.len() as u64)
    {
        return Err(invalid());
    }
    let mut format = None;
    let mut data = None;
    let mut cursor = 12;
    while cursor < bytes.len() {
        let name = bytes.get(cursor..cursor + 4).ok_or_else(invalid)?;
        let size = rd32(bytes, cursor + 4).ok_or_else(invalid)? as usize;
        let begin = cursor + 8;
        let end = begin.checked_add(size).ok_or_else(invalid)?;
        let chunk = bytes.get(begin..end).ok_or_else(invalid)?;
        match name {
            b"fmt " if format.is_none() => format = Some(chunk),
            b"data" if data.is_none() => data = Some(chunk),
            b"fmt " | b"data" => return Err(invalid()),
            _ => {}
        }
        cursor = end.checked_add(size % 2).ok_or_else(invalid)?;
        if cursor > bytes.len() {
            return Err(invalid());
        }
    }
    let fmt = format.ok_or_else(invalid)?;
    let data = data.ok_or_else(invalid)?;
    let channels = rd16(fmt, 2).ok_or_else(invalid)? as usize;
    let rate = rd32(fmt, 4).ok_or_else(invalid)? as usize;
    let frame = channels.checked_mul(2).ok_or_else(invalid)?;
    if rd16(fmt, 0) != Some(1)
        || rd16(fmt, 14) != Some(16)
        || !(1..=2).contains(&channels)
        || !(8000..=48000).contains(&rate)
        || rd16(fmt, 12) != Some(frame as u16)
        || rd32(fmt, 8) != Some((rate * frame) as u32)
        || data.len() % frame != 0
        || data.len() / frame > rate * 120
    {
        return Err(invalid());
    }
    let frames_total = data.len() / frame;
    let bins = frames_total * 4 / rate;
    if !(1..=WINDOWS).contains(&bins) {
        return Err(invalid());
    }

    // Hann windowed frequency bins from 44–156 Hz (4 Hz spacing). Energy
    // stays separate per channel so anti-phase stereo cannot cancel the bass.
    // 250ms windows have no carry, so digital silence stays silent.
    let samples_per_window = rate / 4;
    let hann: Vec<f64> = (0..samples_per_window)
        .map(|i| {
            0.5 - 0.5 * (i as f64 * std::f64::consts::TAU / (samples_per_window - 1) as f64).cos()
        })
        .collect();
    let freq: Vec<f64> = (11..=39)
        .map(|bin| 2.0 * (std::f64::consts::TAU * f64::from(bin * 4) / rate as f64).cos())
        .collect();
    let mut levels = Vec::with_capacity(bins);
    for window in 0..bins {
        if stop.is_cancelled() {
            return Err("interrupted".into());
        }
        let first = window * rate / 4;
        let raw = &data[first * frame..(first + samples_per_window) * frame];
        let mut bass = 0.0;
        for channel in 0..channels {
            let samples: Vec<f64> = raw
                .chunks_exact(frame)
                .zip(&hann)
                .map(|(f, &gain)| {
                    f64::from(i16::from_le_bytes([f[2 * channel], f[2 * channel + 1]])) * gain
                        / 32768.0
                })
                .collect();
            for &k in &freq {
                let mut a = 0.0;
                let mut b = 0.0;
                for &sample in &samples {
                    let v = sample + k * a - b;
                    b = a;
                    a = v;
                }
                bass += (a * a + b * b - k * a * b).max(0.0);
            }
        }
        levels.push(bass.sqrt() / samples_per_window as f64 / (channels as f64).sqrt());
    }
    let peak = levels.iter().copied().fold(0.0, f64::max);
    let mut rates = Vec::with_capacity(bins);
    let intensity = levels
        .into_iter()
        .map(|energy| {
            // Absolute gate avoids normalizing numerical leakage or quiet room
            // noise into a full-strength plan; peak normalization is track-local.
            let strength = if energy < 0.0007 {
                0.0
            } else {
                (energy / peak).clamp(0.0, 1.0)
            };
            rates.push((strength * f64::from(LIMIT)).round() as u8);
            (strength * 100.0).round() as u8
        })
        .collect();
    let mut plan = Plan::new(rates);
    plan.bass_percent = Some(intensity);
    Ok(plan)
}

pub(super) struct Player {
    child: Child,
    feed: tokio::task::JoinHandle<()>,
    drain: tokio::task::JoinHandle<()>,
}

impl Player {
    pub(super) async fn start(bytes: Vec<u8>) -> Result<(Self, Instant), String> {
        // No arbitrary argument or filename reaches the player. ffplay receives
        // only already validated PCM bytes via its one allowlisted protocol.
        let mut child = Command::new("ffplay")
            .args([
                "-nodisp",
                "-autoexit",
                "-stats",
                "-loglevel",
                "warning",
                "-protocol_whitelist",
                "pipe",
                "-f",
                "wav",
                "-i",
                "pipe:0",
                "-af",
                "apad=pad_dur=0.25",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                format!("audio player ffplay unavailable ({e}); install FFmpeg or use --no-audio")
            })?;
        let mut input = child.stdin.take().ok_or("ffplay stdin unavailable")?;
        let stderr = child.stderr.take().ok_or("ffplay stderr unavailable")?;
        let feed = tokio::spawn(async move {
            let _ = input.write_all(&bytes).await;
        });
        let (clock_tx, clock_rx) = tokio::sync::oneshot::channel();
        let drain = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut send_clock = Some(clock_tx);
            let mut chunk = Vec::new();
            while reader
                .read_until(b'\r', &mut chunk)
                .await
                .is_ok_and(|n| n > 0)
            {
                if let Some(tx) = send_clock.take() {
                    let position =
                        String::from_utf8_lossy(&chunk)
                            .lines()
                            .last()
                            .and_then(|line| {
                                let mut parts = line.split_whitespace();
                                let t = parts.next()?.parse::<f64>().ok()?;
                                (parts.next()? == "M-A:" && (0.0..=0.5).contains(&t)).then_some(t)
                            });
                    if let Some(t) = position {
                        let _ = tx.send(Instant::now() - Duration::from_secs_f64(t));
                    } else {
                        send_clock = Some(tx);
                    }
                }
                chunk.clear();
            }
        });
        let player = Self { child, drain, feed };
        let start = timeout(Duration::from_secs(5), clock_rx)
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or(
                "ffplay did not start its audio clock; check your sound device or use --no-audio",
            )?;
        Ok((player, start))
    }
    pub(super) async fn finish(&mut self, interrupted: bool) -> bool {
        if interrupted {
            let _ = self.child.kill().await;
            return true;
        }
        matches!(timeout(Duration::from_secs(2), self.child.wait()).await, Ok(Ok(status)) if status.success())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.feed.abort();
        self.drain.abort();
    }
}
