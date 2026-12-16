#!/usr/bin/env python3
"""Exercise the unified wsGator diagnostic workbench through a real Unix PTY."""
import argparse
import codecs
import fcntl
import json
import os
from pathlib import Path
import pty
import signal
import subprocess
import sys
import tempfile
import termios

import pyte

from bench_demo import demo_wav, verify_measurement
from tui_smoke import Terminal


# Darwin revokes the slave PTY when its controlling session leader exits.
# Observe settings while a small parent still owns the same PTY after wsGator
# exits. This checks actual restoration, rather than relying on a closed tty.
PTY_OWNER = r"""
import subprocess
import sys
import termios

before = termios.tcgetattr(0)
exit_code = subprocess.call([sys.argv[1]])
after = termios.tcgetattr(0)
restored = before == after
print(f"WSGATOR_PTY_RESTORED={int(restored)}", flush=True)
sys.exit(exit_code if exit_code else (0 if restored else 3))
"""


class WorkbenchTerminal(Terminal):
    def __init__(self, directory, binary):
        self.master, self.slave = pty.openpty()
        self.original = termios.tcgetattr(self.slave)
        self.screen = pyte.Screen(116, 35)
        self.stream = pyte.Stream(self.screen)
        self.decoder = codecs.getincrementaldecoder("utf-8")("replace")
        self.raw = bytearray()
        self.resize(116, 35)
        env = dict(os.environ, TERM="xterm-256color", COLORTERM="truecolor",
                   XDG_CONFIG_HOME=str(directory / "config"))
        env.pop("NO_COLOR", None)
        env.setdefault("SDL_AUDIODRIVER", "dummy")
        self.process = subprocess.Popen(
            [sys.executable, "-c", PTY_OWNER, str(binary.resolve())], cwd=directory, env=env,
            stdin=self.slave, stdout=self.slave, stderr=self.slave,
            start_new_session=True,
            preexec_fn=lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0),
        )


    def close(self):
        if self.process.poll() is None:
            try:
                os.killpg(self.process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        super().close()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--screenshots", type=Path)
    parser.add_argument("--native-binary", type=Path)
    parser.add_argument("--audio", action="store_true", help="also drive ffplay with SDL dummy audio")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="wsgator-workbench-smoke-") as path:
        cwd = Path(path)
        (cwd / "bass.wav").write_bytes(demo_wav())
        terminal = WorkbenchTerminal(cwd, args.binary)
        try:
            exercise(terminal, cwd, args.screenshots, args.audio)
        finally:
            terminal.close()
        if args.native_binary:
            native = WorkbenchTerminal(cwd, args.native_binary)
            try:
                native.wait("Native deck")
                native.send("d")
                native.wait("MISSION PARAMETERS")
                native.send("q")
                native.wait("[1] Bench")
                native.send("q")
                assert native.process.wait(timeout=5) == 0
            finally:
                native.close()


def exercise(terminal, cwd, screenshots, audio):
    for label in ("[1] Bench", "[2] Tools", "[3] Sessions"):
        terminal.wait(label)

    def set_field(value):
        terminal.send("\x15")
        terminal.send("\x1b[200~" + value + "\x1b[201~")
        terminal.send("\r")

    def read_report(name):
        return json.loads((cwd / name).read_text(encoding="utf-8"))

    terminal.send("\t\r")
    set_field("4")
    terminal.send("s")
    terminal.wait("Actual")
    terminal.screenshot(screenshots, "workbench-profile")
    terminal.wait("Session saved", timeout=10)
    assert any(v in terminal.text for v in ("Pass", "LoadNotReached")), terminal.text

    terminal.send("m")
    terminal.wait("Music")
    terminal.send("b")
    terminal.wait("bass.wav")
    terminal.send("\x1b[B\r")
    terminal.send("\t\r")
    terminal.send("s")
    terminal.wait("Bass")
    terminal.wait("Actual")
    terminal.wait("100%")
    terminal.screenshot(screenshots, "workbench-live-music")
    terminal.wait("Session saved", timeout=10)
    assert any(v in terminal.text for v in ("Pass", "LoadNotReached")), terminal.text
    terminal.send("3")
    terminal.wait("Music")
    terminal.send("e")
    terminal.wait("Export result")
    set_field("music result.json")
    report = read_report("music result.json")
    verify_measurement(report, "PTY music")
    assert not report["audio_started"], report
    windows = report["windows"]
    assert len(windows) == 16 and windows[-1]["end_ms"] == 4000, windows
    assert all(w["sent"] == w["echoed"] == 0 for w in windows[:4] + windows[-4:])
    assert any(w["sent"] > 0 for w in windows[4:-4])

    terminal.send("p")
    terminal.wait("Save replay plan")
    set_field("saved plan.json")
    plan = read_report("saved plan.json")
    assert plan == report["plan"]
    terminal.send("r")
    terminal.wait("Actual")
    terminal.wait("Session saved", timeout=10)
    assert any(v in terminal.text for v in ("Pass", "LoadNotReached")), terminal.text
    terminal.send("3")
    terminal.screenshot(screenshots, "workbench-sessions")

    # Start another full-length plan and stop it through the real keyboard.
    terminal.send("r")
    terminal.wait("Actual")
    terminal.send("x")
    terminal.wait("Interrupted", timeout=10)

    if audio:
        terminal.send("1")
        terminal.wait("Music")
        terminal.send("\t\r")
        terminal.send("s")
        terminal.wait("Audio playing", timeout=10)
        terminal.wait("100%")
        terminal.screenshot(screenshots, "workbench-audio-playing")
        terminal.wait("Session saved", timeout=15)
        assert any(v in terminal.text for v in ("Pass", "LoadNotReached")), terminal.text
        terminal.send("3")
        terminal.send("e")
        terminal.wait("Export result")
        set_field("audio result.json")
        played = read_report("audio result.json")
        verify_measurement(played, "PTY ffplay")
        assert played["audio_started"] and played["plan"] == report["plan"], played

    terminal.send("2")
    terminal.wait("Inspect report")
    terminal.send("g")
    terminal.wait("Choose a diagnostic tool")
    terminal.send("\x1b")
    fixture = Path(__file__).resolve().parents[1] / "docs" / "examples" / "reference-report.json"
    (cwd / "reference report.json").write_bytes(fixture.read_bytes())
    terminal.send("\r")
    set_field("reference report.json")
    terminal.screenshot(screenshots, "workbench-tools")
    terminal.send("s")
    terminal.wait("Finished")
    terminal.wait("wsGator summary")
    terminal.screenshot(screenshots, "workbench-inspect")
    terminal.send("1")
    terminal.resize(64, 20)
    terminal.pump(0.3)
    terminal.wait("Bench")
    terminal.screenshot(screenshots, "workbench-compact")
    terminal.send("q")
    terminal.process.wait(timeout=5)
    assert terminal.process.returncode == 0
    terminal.pump()
    assert b"WSGATOR_PTY_RESTORED=1" in terminal.raw
    assert b"\x1b[?1049l" in terminal.raw
    print("Workbench PTY: default launch, profile, bass/silence, report and plan export, "
          "replay, interruption, tabs, compact viewport and terminal restoration passed.")


if __name__ == "__main__":
    main()
