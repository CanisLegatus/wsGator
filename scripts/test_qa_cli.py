"""Exercise the actual CLI against deterministic synthetic reports."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/debug/wsgator"
FIXTURE = ROOT / "scripts/qa_loopback.py"


class OfflineCliTests(unittest.TestCase):
    def test_check_and_metrics_for_fixture_reports(self):
        for case, expected in (("success", 0), ("refused", 1), ("wrong-response", 1)):
            with self.subTest(case=case), tempfile.TemporaryDirectory() as output:
                report = subprocess.run(
                    [sys.executable, str(FIXTURE), case],
                    capture_output=True, timeout=5,
                )
                self.assertEqual(report.returncode, expected, report.stderr)
                path = Path(output) / "report.json"
                payload = json.loads(report.stdout)
                payload["target"] = "ws://localhost/private-path?key=NEVER_EXPORT_ME"
                path.write_text(json.dumps(payload), encoding="utf-8")
                check = subprocess.run(
                    [str(BIN), "check", str(path), "--min-connected", "1", "--max-errors", "0"],
                    capture_output=True, timeout=5,
                )
                self.assertEqual(check.returncode, expected, check.stderr)
                metrics = subprocess.run(
                    [str(BIN), "metrics", str(path)], capture_output=True, timeout=5,
                )
                self.assertEqual(metrics.returncode, 0, metrics.stderr)
                self.assertIn(f"wsgator_errors {expected}".encode(), metrics.stdout.splitlines())
                self.assertNotIn(b"NEVER_EXPORT_ME", metrics.stdout)

    def test_metrics_invalid_input_has_no_partial_output(self):
        with tempfile.TemporaryDirectory() as output:
            invalid = Path(output) / "bad.json"
            invalid.write_text('{"schema_version":2}', encoding="utf-8")
            result = subprocess.run(
                [str(BIN), "metrics", str(invalid)], capture_output=True, timeout=5
            )
            self.assertEqual(result.returncode, 2)
            self.assertEqual(result.stdout, b"")


if __name__ == "__main__":
    unittest.main()
