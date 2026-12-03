import json
from pathlib import Path
import subprocess
import sys
import unittest


class FixtureTests(unittest.TestCase):
    def test_command(self):
        script = Path(__file__).with_name("qa_loopback.py")
        for case, status, count, size in [
            ("success", 0, 1, 15), ("refused", 1, 0, 0), ("wrong-response", 1, 1, 17)
        ]:
            with self.subTest(case=case):
                cmd = [sys.executable, str(script), case]
                result = subprocess.run(cmd, capture_output=True, timeout=5)
                self.assertEqual(result.returncode, status)
                self.assertEqual(result.stdout, subprocess.run(cmd, capture_output=True, timeout=5).stdout)
                report = json.loads(result.stdout)
                self.assertEqual(report["schema_version"], 1)
                self.assertEqual(report["messages_received"], count)
                self.assertEqual(report["bytes_received"], size)
                expected_errors = {
                    "success": {}, "refused": {"connect": 1},
                    "wrong-response": {"application_mismatch": 1},
                }
                self.assertEqual(report["errors"], expected_errors[case])
