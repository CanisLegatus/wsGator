"""Unix PTY smoke of the real offline inspector (requires pyte)."""
import codecs
import fcntl
import os
from pathlib import Path
import pty
import select
import signal
import struct
import subprocess
import termios
import time

import pyte

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "target/debug/wsgator"
EXAMPLES = ROOT / "docs/examples"


def run(no_color, stop_by_signal):
    master, slave = pty.openpty()
    original = termios.tcgetattr(slave)
    env = dict(os.environ, TERM="xterm-256color")
    env.pop("NO_COLOR", None)
    if no_color:
        env["NO_COLOR"] = "1"
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    screen = pyte.Screen(80, 24)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder("utf-8")("replace")
    observed = bytearray()

    def expect(needle):
        end = time.monotonic() + 6
        while needle not in "\n".join(screen.display):
            assert child.poll() is None, (child.returncode, bytes(observed))
            remaining = end - time.monotonic()
            assert remaining > 0, (needle, screen.display)
            if select.select([master], [], [], min(0.25, remaining))[0]:
                data = os.read(master, 65536)
                observed.extend(data)
                stream.feed(decoder.decode(data))

    child = None
    try:
        child = subprocess.Popen(
            [str(APP), "inspect", str(EXAMPLES / "regression-report.json"),
             "--baseline", str(EXAMPLES / "reference-report.json")],
            stdin=slave, stdout=slave, stderr=slave, env=env, start_new_session=True,
        )
        expect("52.000")
        expect("40.000")
        os.write(master, b"2")
        expect("Error group")
        if stop_by_signal:
            child.send_signal(signal.SIGINT)
        else:
            os.write(master, b"q")
        assert child.wait(timeout=5) == 0
        assert termios.tcgetattr(slave) == original, "terminal modes were not restored"
        assert b"ws://127" not in observed, "report target leaked to screen"
    finally:
        if child is not None and child.poll() is None:
            child.kill()
            child.wait(timeout=5)
        os.close(master)
        os.close(slave)


def run_browse():
    master, slave = pty.openpty()
    original = termios.tcgetattr(slave)
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    child = None
    screen = pyte.Screen(80, 24)
    stream = pyte.Stream(screen)
    decode = codecs.getincrementaldecoder("utf-8")("replace")
    try:
        child = subprocess.Popen(
            [str(APP), "browse", str(EXAMPLES), "--policy", str(EXAMPLES / "archive-thresholds.json")], stdin=slave, stdout=slave,
            stderr=slave, env=dict(os.environ, TERM="xterm-256color"),
            start_new_session=True,
        )

        def expect(text):
            end = time.monotonic() + 6
            while text not in "\n".join(screen.display):
                assert child.poll() is None, (child.returncode, screen.display)
                assert time.monotonic() < end, (text, screen.display)
                if select.select([master], [], [], 0.1)[0]:
                    stream.feed(decode.decode(os.read(master, 65536)))

        expect("ARCHIVE")
        expect("GATE FAIL")
        os.write(master, b"b")
        expect("Base #1")
        os.write(master, b"\x1b[B\r")
        expect("OFFLINE INSPECTOR")
        expect("52.000")
        expect("40.000")
        os.write(master, b"q")
        assert child.wait(timeout=5) == 0
        assert termios.tcgetattr(slave) == original
    finally:
        if child is not None and child.poll() is None:
            child.kill()
            child.wait(timeout=5)
        os.close(master)
        os.close(slave)


if __name__ == "__main__":
    run(no_color=False, stop_by_signal=False)
    run(no_color=True, stop_by_signal=True)
    run_browse()
    print("Inspector PTY passed: baseline, tabs, no color, quit, SIGINT, terminal restoration.")
