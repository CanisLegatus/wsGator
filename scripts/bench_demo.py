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


def smoke(binary: Path, with_audio: bool) -> None:
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        track = folder / "bass.wav"
        plan = folder / "plan.json"
        track.write_bytes(demo_wav())
        music = run(binary, ["bench", "music", track, "--no-audio", "--save-plan", plan, "--json"])
        a = json.loads(music.stdout)
        b = json.loads(run(binary, ["bench", "replay", plan, "--quiet", "--json"]).stdout)
        assert a["scope"] == b["scope"] == "built-in-loopback-only"
        assert a["verdict"] == b["verdict"] == "pass"
        assert a["plan"] == b["plan"]
        assert not a["audio_started"] and not b["audio_started"]
        assert "bass" in music.stderr and "msg/s (window)" in music.stderr
        w = a["windows"]
        assert len(w) == 16 and w[-1]["end_ms"] == 4000
        assert all(x["sent"] == x["echoed"] == 0 for x in w[:4] + w[-4:])
        assert any(x["sent"] > 0 for x in w[4:-4])
        assert [x["sent"] for x in w] == [x["sent"] for x in b["windows"]]
        hostile = folder / "outside.json"
        raw = json.loads(plan.read_text())
        raw["url"] = "ws://example.invalid"
        hostile.write_text(json.dumps(raw))
        assert run(binary, ["bench", "replay", hostile], check=False).returncode == 2

        reconnect = json.loads(run(binary, ["bench", "profile", "reconnect", "--seconds", "4", "--quiet", "--json"]).stdout)
        assert reconnect["verdict"] == "pass" and reconnect["fixture_drop_observed"]
        assert reconnect["reconnected_at_ms"] >= 1999 and reconnect["reconnect_elapsed_ms"] < 300
        assert reconnect["windows"][-1]["echoed"] > 0
        recovery = json.loads(run(binary, ["bench", "profile", "peak-recovery", "--seconds", "4", "--json", "--quiet"]).stdout)
        assert recovery["verdict"] == "pass" and recovery["recovery_confirmed_at_ms"] == 2500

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
            result = run(binary, ["bench", "music", track, "--json", "--quiet"],
                         env={**os.environ, "SDL_AUDIODRIVER": "dummy"})
            played = json.loads(result.stdout)
            assert played["verdict"] == "pass" and played["audio_started"]
            assert played["plan"] == a["plan"]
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
