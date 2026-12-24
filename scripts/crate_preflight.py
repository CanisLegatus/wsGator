#!/usr/bin/env python3
"""Verify the wsgator crate and its installed diagnostic CLI using a warm Cargo cache."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]

# Review this list when changing the package surface, including when adding fixtures.
FILES = set("""
Cargo.lock
Cargo.toml
Cargo.toml.orig
README.md
LICENSE
src/archive.rs
src/archive_view.rs
src/bench.rs
src/bench/audio.rs
src/check.rs
src/config.rs
src/contract_demo.rs
src/digest.rs
src/engine.rs
src/grpc_capture.rs
src/html_report.rs
src/junit_report.rs
src/lib.rs
src/load.rs
src/main.rs
src/metrics_export.rs
src/offline_view.rs
src/probe.rs
src/recovery.rs
src/report.rs
src/sse_capture.rs
src/tools.rs
src/tools/picker.rs
src/trend.rs
src/tui/demo.rs
src/tui/form.rs
src/tui/mod.rs
src/tui/state.rs
src/tui/tests.rs
src/tui/view.rs
src/workbench/mod.rs
src/workbench/tools.rs
src/workbench/view.rs
tests/archive_cli.rs
tests/check_cli.rs
tests/fixtures/archive-thresholds.json
tests/fixtures/ci-thresholds.json
tests/fixtures/reference-report.json
tests/fixtures/regression-report.json
tests/fixtures/sample-event-stream.sse
tests/fixtures/sample-grpc-envelopes.bin
tests/fixtures/trend/recovered-latency-report.json
tests/grpc_cli.rs
tests/integration.rs
tests/lab_cli.rs
tests/sse_cli.rs
tests/trend_cli.rs
""".split())
# Cargo may include these when packaging from Git instead of a source tarball.
OPTIONAL_FILES = {".cargo_vcs_info.json", ".gitignore"}
FIXTURES = ("reference-report.json", "regression-report.json", "sample-grpc-envelopes.bin")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def run(*args, cwd, timeout=30, expected=0):
    result = subprocess.run(
        args, cwd=cwd, timeout=timeout, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, encoding="utf-8",
    )
    if result.returncode != expected:
        raise ValueError(
            f"{Path(args[0]).name} {args[1]}: expected exit {expected}, "
            f"got {result.returncode}\n{result.stderr.strip()}"
        )
    return result


def verify_listing(lines):
    listing = set(lines)
    missing = FILES - listing
    extras = listing - FILES - OPTIONAL_FILES
    require(len(lines) == len(listing), "cargo package --list reported duplicate paths")
    require(not missing, f"missing package files: {', '.join(sorted(missing))}")
    require(not extras, f"cargo package --list reported {len(extras)} unreviewed path(s)")
    return listing


def unpack(archive, destination, listing):
    prefix = archive.stem
    expected = {f"{prefix}/{name}": name for name in listing}
    seen = set()
    expanded_bytes = 0
    with tarfile.open(archive, "r:gz") as contents:
        for member in contents:
            name = expected.get(member.name)
            require(name is not None, "archive contains an unexpected path")
            require(name not in seen, "archive contains a duplicate path")
            require(member.type in (tarfile.REGTYPE, tarfile.AREGTYPE) and not member.sparse,
                    "archive member is not a plain file")
            expanded_bytes += member.size
            require(expanded_bytes <= 2 * 1024 * 1024, "crate expands beyond the 2 MiB preflight limit")
            seen.add(name)
            # Use allowlisted paths only. Do not restore tar permissions or links.
            path = destination / prefix / name
            path.parent.mkdir(parents=True, exist_ok=True)
            with contents.extractfile(member) as source, path.open("xb") as target:
                shutil.copyfileobj(source, target)
    require(seen == listing, "archive is missing paths from cargo package --list")
    return destination / prefix


def smoke(binary, fixture_root, directory, version):
    directory.mkdir()
    for name in FIXTURES:
        source = fixture_root / name
        require(source.is_file() and source.resolve() == source, f"invalid packaged fixture: {name}")
        shutil.copyfile(source, directory / name)
    version_output = run(binary, "--version", cwd=directory).stdout.strip()
    require(version_output == f"wsgator {version}", "unexpected installed version")

    help_text = run(binary, "--help", cwd=directory).stdout
    require("diagnostic container (no load generation)" in help_text,
            "installed binary did not identify itself as the diagnostic CLI")
    require("--url" not in help_text and "--connections" not in help_text,
            "installed CLI advertises load options")
    require("unified terminal workbench" in run(binary, "tui", "--help", cwd=directory).stdout,
            "installed diagnostic CLI does not expose the workbench")
    for name in ("silent", "ping-pong", "flood"):
        # --help also keeps the check inert if a command is accidentally enabled.
        rejected = run(binary, name, "--help", cwd=directory, expected=2)
        require(f"unrecognized subcommand '{name}'" in rejected.stderr,
                f"diagnostic CLI did not reject {name} as an unknown command")

    baseline, regression, capture = FIXTURES
    html = run(binary, "trend", "--html", baseline, regression, cwd=directory).stdout
    require(html.startswith("<!doctype html>") and "</html>" in html
            and all(marker in html for marker in ("1 (baseline)", "+30.00%", "Content-Security-Policy")),
            "trend did not produce the expected standalone HTML")
    require(not any(marker in html for marker in (baseline, regression, "127.0.0.1", "<script", "<link")),
            "trend HTML exposed fixture details or active resources")

    junit = run(binary, "trend", "--junit", "--max-ping-p95-increase-pct", "25",
                baseline, regression, cwd=directory, expected=1).stdout
    suite = ET.fromstring(junit).find("testsuite")
    require(suite is not None and suite.get("failures") == "1"
            and suite.findtext("./testcase[@name='p95-threshold']/failure")
            == "run 2: p95 increase exceeds 25%",
            "installed trend CLI did not report the expected JUnit failure")

    # The public capture has two complete envelopes and a truncated third payload.
    output = run(binary, "grpc", capture, "--json", "--expect-messages", "2",
                 cwd=directory, expected=1).stdout
    report = json.loads(output)
    require(report["grpc_capture_schema_version"] == 1 and report["verdict"] == "fail"
            and report["summary"] == {"messages": 2, "compressed_messages": 1,
                                      "payload_bytes": 51, "issue": "truncated_payload"},
            "unexpected saved gRPC capture verdict or counters")
    require("local example" not in output and "synthetic response" not in output,
            "gRPC output exposed fixture payload")


def preflight():
    package = tomllib.loads((ROOT / "wsgator" / "Cargo.toml").read_text(encoding="utf-8"))["package"]
    version = package["version"]
    fixtures = ROOT / "wsgator" / "tests" / "fixtures"
    for filename in sorted(FILES):
        prefix = "tests/fixtures/"
        if filename.startswith(prefix):
            relative = filename.removeprefix(prefix)
            require((fixtures / relative).read_bytes() == (ROOT / "docs" / "examples" / relative).read_bytes(),
                    f"packaged fixture no longer matches public example: {relative}")
    require((ROOT / "wsgator" / "LICENSE").read_bytes() == (ROOT / "LICENSE").read_bytes(),
            "packaged license no longer matches the root license")
    cache = os.environ.get("CARGO_TARGET_DIR")
    require(not cache or Path(cache).is_absolute(), "CARGO_TARGET_DIR must be absolute when set")
    with tempfile.TemporaryDirectory(prefix="wsgator-crate-preflight-") as temporary:
        work = Path(temporary).resolve()
        package_target = work / "package-target"
        package_command = ("cargo", "package", "--locked", "--offline", "-p", "wsgator",
                           "--target-dir", package_target)
        listing = verify_listing(run(*package_command, "--list", cwd=ROOT, timeout=120).stdout.splitlines())
        run(*package_command, cwd=ROOT, timeout=900)
        archive = package_target / "package" / f"wsgator-{version}.crate"
        crate = unpack(archive, work / "unpacked", listing)
        print(f"Verified {archive.name} ({len(listing)} files):", flush=True)
        print("\n".join(sorted(listing)), flush=True)

        run("cargo", "test", "--locked", "--offline", "--features", "diagnostic-container",
            "--test", "archive_cli", "--test", "trend_cli", "--test", "grpc_cli",
            "--test", "sse_cli", "--target-dir", cache or package_target, cwd=crate, timeout=900)

        install_root = work / "install"
        run("cargo", "install", "--path", crate, "--locked", "--offline", "--root", install_root,
            "--no-default-features", "--features", "diagnostic-container", "--bin", "wsgator",
            "--target-dir", cache or package_target, cwd=work, timeout=900)
        binary = install_root / "bin" / ("wsgator.exe" if os.name == "nt" else "wsgator")
        smoke(binary, crate / "tests" / "fixtures", work / "smoke", version)
    print(f"wsgator {version}: isolated diagnostic install and offline CLI checks passed")


if __name__ == "__main__":
    try:
        preflight()
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired, tarfile.TarError) as error:
        sys.exit(f"crate preflight failed: {error}")
