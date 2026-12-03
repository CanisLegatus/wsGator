"""Parse JUnit XML emitted by the offline trend CLI."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("WSGATOR_BIN", ROOT / "target/debug/wsgator"))
FIXTURES = ROOT / "wsgator/tests/fixtures"
BASELINE = FIXTURES / "reference-report.json"
REGRESSION = FIXTURES / "regression-report.json"
RECOVERED = FIXTURES / "trend/recovered-latency-report.json"
CHECKS = ["run-health", "baseline-comparability", "p95-threshold"]


def trend(*args):
    return subprocess.run([BIN, "trend", *args], capture_output=True, timeout=10)


class TrendJunitTests(unittest.TestCase):
    def report(self, output, code, failures=0, skipped=0):
        self.assertEqual(output.returncode, code, output.stderr)
        self.assertEqual(output.stderr, b"")
        root = ET.fromstring(output.stdout)
        self.assertEqual(root.tag, "testsuites")
        suite, = root.findall("testsuite")
        self.assertEqual(suite.attrib, {
            "name": "wsgator.trend", "tests": "3", "failures": str(failures),
            "errors": "0", "skipped": str(skipped),
        })
        cases = suite.findall("testcase")
        self.assertEqual([case.attrib["name"] for case in cases], CHECKS)
        self.assertEqual(len(suite.findall("./testcase/failure")), failures)
        self.assertEqual(len(suite.findall("./testcase/skipped")), skipped)
        return cases

    def test_gate_matches_json_and_text_at_and_above_threshold(self):
        for limit, code in (("30", 0), ("25", 1)):
            with self.subTest(limit=limit):
                args = ("--max-ping-p95-increase-pct", limit, BASELINE, REGRESSION, RECOVERED)
                output = trend("--junit", *args)
                cases = self.report(output, code, failures=code)
                json_output = trend("--json", *args)
                text_output = trend(*args)
                self.assertEqual(json_output.returncode, code)
                self.assertEqual(text_output.returncode, code)
                report = json.loads(json_output.stdout)
                self.assertEqual(report["verdict"], "fail" if code else "pass")
                self.assertEqual(report["first_regression"], 2 if code else None)
                if code:
                    detail = "run 2: p95 increase exceeds 25%"
                    self.assertEqual(cases[2].findtext("failure"), detail)
                    self.assertEqual(report["failures"], [detail])
                    self.assertIn(f"FAIL: {detail}".encode(), text_output.stdout)
                else:
                    self.assertIn(b"PASS:", text_output.stdout)

    def test_unclean_and_incomparable_runs_report_only_safe_details(self):
        with tempfile.TemporaryDirectory() as directory:
            current = Path(directory) / "private-report.xml.json"
            value = json.loads(BASELINE.read_bytes())
            value.update(target="wss://private.invalid/?redacted=yes", interrupted=True,
                         errors={"<private-error>": 1}, payload="private-payload")
            current.write_text(json.dumps(value), encoding="utf-8")
            output = trend("--junit", "--max-ping-p95-increase-pct", "30", BASELINE, current)
            cases = self.report(output, 1, failures=2)
            self.assertEqual(cases[0].findtext("failure"), "run 2 did not complete cleanly")
            self.assertEqual(cases[1].findtext("failure"), "run 2 cannot be compared to baseline")
            self.assertNotIn(b"private", output.stdout)
            self.assertNotIn(b"127.0.0.1", output.stdout)

    def test_unrequested_gate_is_skipped_and_html_still_works(self):
        self.report(trend("--junit", BASELINE, REGRESSION), 0, skipped=3)
        html = trend("--html", BASELINE, REGRESSION)
        self.assertEqual(html.returncode, 0)
        self.assertTrue(html.stdout.startswith(b"<!doctype html>"))
        self.assertIn(b"+30.00%", html.stdout)

    def test_invalid_input_and_conflicting_formats_have_no_xml(self):
        for options in (("--json",), ("--html",), ("--max-ping-p95-increase-pct", "-1")):
            with self.subTest(options=options):
                output = trend("--junit", *options, BASELINE, REGRESSION)
                self.assertEqual(output.returncode, 2)
                self.assertEqual(output.stdout, b"")
        with tempfile.TemporaryDirectory() as directory:
            invalid = Path(directory) / "invalid.json"
            invalid.write_text('{"schema_version":2}', encoding="utf-8")
            output = trend("--junit", BASELINE, invalid)
            self.assertEqual(output.returncode, 2)
            self.assertEqual(output.stdout, b"")
            self.assertIn(b"run 2:", output.stderr)


if __name__ == "__main__":
    unittest.main()
