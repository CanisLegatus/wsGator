"""Create an original demo and exercise actual diagnostic CLI entry points."""
import argparse
import io
import json
import math
import os
from pathlib import Path
import signal
import struct
import subprocess
import tempfile
import time
import wave


def demo_wav() -> bytes:
    """4 seconds: silence, four 80Hz beats, then silence."""
    rate = 16000
    frames = []
    for i in range(4 * rate):
        t = i / rate
        beat = (t - 1) % 0.5
        scale = math.sin(math.pi * beat / 0.18) ** 2 if 1 <= t < 3 and beat < 0.18 else 0
        frames.append(int(12000 * scale * math.sin(math.tau * 80 * t)))
    output = io.BytesIO()
    with wave.open(output, "wb") as track:
        track.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        track.writeframes(struct.pack(f"<{len(frames)}h", *frames))
    return output.getvalue()


def run(binary: Path, args: list[str], check: bool = True, **kw):
    completed = subprocess.run([str(binary.resolve()), *map(str, args)], capture_output=True,
                               text=True, timeout=40, **kw)
    if check and completed.returncode != 0:
        raise AssertionError(f"bench command exited {completed.returncode}: "
                             f"{completed.stderr}\n{completed.stdout}")
    return completed


def verify_measurement(result, label, returncode=None):
    """Check result integrity, not a real-time throughput guarantee from CI."""
    assert result["scope"] == "built-in-loopback-only" and result["fixture_errors"] == 0, (label, result)
    plan = result["plan"]
    rows = result["windows"]
    assert plan["window_ms"] == 250 and len(rows) == result["completed_windows"] == len(plan["target_msg_per_sec"]), (label, result)
    scheduled = sent = fractional = 0
    for i, (row, desired) in enumerate(zip(rows, plan["target_msg_per_sec"])):
        quota, fractional = divmod(desired + fractional, 4)
        assert row["complete"] and row["end_ms"] == 250 * (i + 1), (label, row)
        assert row["target_msg_per_sec"] == desired and row["scheduled"] == quota, (label, row)
        assert 0 <= row["echoed"] == row["sent"] <= quota <= 5, (label, row)
        assert row["missed"] == quota - row["sent"], (label, row)
        scheduled += quota
        sent += row["sent"]
    missed = scheduled - sent
    assert sent * 5 >= scheduled * 4 and result["missed"] == missed, (label, result)
    verdict = "load_not_reached" if missed else "pass"
    assert result["verdict"] == verdict, (label, result)
    if returncode is not None:
        assert returncode == (1 if missed else 0), (label, returncode, result)
    if missed:
        print(f"{label}: {sent}/{scheduled} sent; missed load was correctly rejected")


def measure(binary, args, label, **kw):
    outcome = run(binary, args, check=False, **kw)
    try:
        result = json.loads(outcome.stdout)
    except ValueError as exc:
        raise AssertionError(f"{label}: invalid report (exit {outcome.returncode}): {outcome.stderr}") from exc
    verify_measurement(result, label, outcome.returncode)
    return result, outcome.stderr


def smoke(binary: Path, with_audio: bool) -> None:
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        track = folder / "bass.wav"
        plan = folder / "plan.json"
        track.write_bytes(demo_wav())
        # Preserve a strict success case on every platform with only two
        # well-separated slots. High-rate profiles below test observed facts.
        steady = folder / "controlled.json"
        steady.write_text(json.dumps({"version": 1, "window_ms": 250,
                                      "target_msg_per_sec": [4, 0, 4, 0]}))
        completed = run(binary, ["bench", "replay", steady, "--quiet", "--json"])
        controlled = json.loads(completed.stdout)
        verify_measurement(controlled, "controlled success", completed.returncode)
        assert controlled["verdict"] == "pass" and [w["sent"] for w in controlled["windows"]] == [1, 0, 1, 0]
        a, chart = measure(binary, ["bench", "music", track, "--no-audio", "--save-plan", plan, "--json"], "music")
        b, _ = measure(binary, ["bench", "replay", plan, "--quiet", "--json"], "replay")
        assert a["plan"] == b["plan"]
        assert not a["audio_started"] and not b["audio_started"]
        assert "bass" in chart and "msg/s (window)" in chart
        for result in (a, b):
            w = result["windows"]
            assert len(w) == 16 and w[-1]["end_ms"] == 4000
            assert all(x["sent"] == x["echoed"] == 0 for x in w[:4] + w[-4:])
            assert any(x["sent"] > 0 for x in w[4:-4])
        hostile = folder / "outside.json"
        raw = json.loads(plan.read_text())
        raw["url"] = "ws://example.invalid"
        hostile.write_text(json.dumps(raw))
        assert run(binary, ["bench", "replay", hostile], check=False).returncode == 2

        reconnect, _ = measure(binary, ["bench", "profile", "reconnect", "--seconds", "4", "--quiet", "--json"], "reconnect")
        assert reconnect["fixture_drop_observed"]
        assert reconnect["reconnected_at_ms"] >= 1999 and reconnect["reconnect_elapsed_ms"] < 300
        assert reconnect["windows"][-1]["echoed"] > 0
        recovery, _ = measure(binary, ["bench", "profile", "peak-recovery", "--seconds", "4", "--json", "--quiet"], "peak recovery")
        confirmed_at = recovery["recovery_confirmed_at_ms"]
        assert confirmed_at is not None and 2500 <= confirmed_at <= 4000
        i = confirmed_at // 250
        assert all(w["echoed"] == w["scheduled"] > 0 for w in recovery["windows"][i-2:i])

        if os.name == "posix":
            proc = subprocess.Popen([str(binary.resolve()), "bench", "profile", "flat", "--json", "--quiet"],
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            try:
                time.sleep(0.75)
                proc.send_signal(signal.SIGINT)
                out, err = proc.communicate(timeout=3)
                assert proc.returncode == 130, err
                interrupted = json.loads(out)
                assert interrupted["verdict"] == "interrupted" and interrupted["completed_windows"] < 48
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()

        if with_audio:
            played, _ = measure(binary, ["bench", "music", track, "--json", "--quiet"],
                                "ffplay", env={**os.environ, "SDL_AUDIODRIVER": "dummy"})
            assert played["audio_started"] and played["plan"] == a["plan"]
    print("local bench demo: bass/silence, deterministic replay, local-only, reconnect, recovery, cancellation passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--write-wav", type=Path)
    parser.add_argument("--audio", action="store_true", help="also exercise ffplay using SDL dummy audio")
    opt = parser.parse_args()
    if not opt.binary and not opt.write_wav:
        parser.error("specify --binary or --write-wav")
    if opt.write_wav:
        opt.write_wav.write_bytes(demo_wav())
    if opt.binary:
        smoke(opt.binary, opt.audio)


if __name__ == "__main__":
    main()
