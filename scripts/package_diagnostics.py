"""Package a tested wsGator binary."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import subprocess
import zipfile

from bench_demo import demo_wav


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--full", action="store_true")
    args = parser.parse_args()
    variant = "full" if args.full else "diagnostics"
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-rc\.[0-9]+)?", args.version):
        parser.error("invalid version")
    system = platform.system().lower()
    arch = platform.machine().lower().replace("amd64", "x86_64").replace("aarch64", "arm64")
    if system not in {"linux", "darwin", "windows"} or arch not in {"x86_64", "arm64"}:
        parser.error("unsupported build platform")
    if system == "darwin":
        system = "macos"
    program = "wsgator.exe" if system == "windows" else "wsgator"
    binary = (args.binary or Path("target/release") / program).resolve()
    version = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=5, check=True)
    if version.stdout.strip() != f"wsgator {args.version}":
        parser.error("binary version does not match the archive")
    help_check = subprocess.run([binary, "silent", "--help"], capture_output=True, timeout=5)
    if help_check.returncode != (0 if args.full else 2):
        parser.error("binary does not match requested edition")
    lab = subprocess.run([binary, "lab", "--json"], capture_output=True, timeout=8, check=True)
    result = json.loads(lab.stdout)
    if result.get("result") != "pass" or result.get("scope") != "built-in-loopback-only":
        parser.error("packaged binary did not pass the local lab")
    label = f"wsgator-{variant}-{args.version}-{system}-{arch}"
    args.out.mkdir(parents=True, exist_ok=True)
    output = args.out / f"{label}.zip"
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as z:
        z.write(binary, program)
        z.write("LICENSE", "LICENSE")
        if not args.full:
            z.writestr("bass-demo.wav", demo_wav())
        usage = ("Press d in Workbench to open the load deck, then 4 for Tools.\n"
                 "Only test services with their operator authorization.\n"
                 if args.full else
                 "No external load generator. Bench uses one fixed local echo socket.\n"
                 "Music demo: wsgator bench music bass-demo.wav --no-audio\n"
                 "For playback install FFmpeg with ffplay, then omit --no-audio.\n")
        z.writestr(
            "README.txt",
            f"wsGator {variant} {args.version}\n"
            "This build includes check, metrics, digest, inspect, browse, catalog, recovery, lab, probe, sse, grpc and trend.\n"
            f"{usage}"
            "Only probe a service with its operator authorization.\n"
            "Run wsgator in a terminal for Bench, Tools and Sessions, or wsgator --help for CLI.\n"
            "Source and documentation: https://github.com/CanisLegatus/wsGator\n",
        )
    with zipfile.ZipFile(output) as z:
        assert z.testzip() is None
        assert z.namelist() == [program, "LICENSE"] + ([] if args.full else ["bass-demo.wav"]) + ["README.txt"]
    with output.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    output.with_suffix(".zip.sha256").write_text(f"{digest}  {output.name}\n", encoding="ascii")
    print(output.name)


if __name__ == "__main__":
    main()
