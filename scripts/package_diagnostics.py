"""Package a tested no-load wsGator diagnostic binary for GitHub Releases."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import subprocess
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-rc\.[0-9]+)?", args.version):
        parser.error("invalid version")
    system = platform.system().lower()
    arch = platform.machine().lower().replace("amd64", "x86_64").replace("aarch64", "arm64")
    if system not in {"linux", "darwin", "windows"} or arch not in {"x86_64", "arm64"}:
        parser.error("unsupported build platform")
    if system == "darwin":
        system = "macos"
    program = "wsgator.exe" if system == "windows" else "wsgator"
    binary = Path("target/release") / program
    version = subprocess.run([binary, "--version"], capture_output=True, text=True, timeout=5, check=True)
    if version.stdout.strip() != f"wsgator {args.version}":
        parser.error("binary version does not match the archive")
    help_check = subprocess.run([binary, "silent", "--help"], capture_output=True, timeout=5)
    if help_check.returncode != 2:
        parser.error("binary is not the restricted diagnostics build")
    lab = subprocess.run([binary, "lab", "--json"], capture_output=True, timeout=8, check=True)
    result = json.loads(lab.stdout)
    if result.get("result") != "pass" or result.get("scope") != "built-in-loopback-only":
        parser.error("packaged binary did not pass the local lab")
    label = f"wsgator-diagnostics-{args.version}-{system}-{arch}"
    args.out.mkdir(parents=True, exist_ok=True)
    output = args.out / f"{label}.zip"
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as z:
        z.write(binary, program)
        z.write("LICENSE", "LICENSE")
        z.writestr(
            "README.txt",
            f"wsGator diagnostics {args.version}\n"
            "This build includes check, metrics, digest, inspect, browse, catalog, recovery, lab, probe, sse, grpc and trend.\n"
            "It does not include load generation. Only probe your own service or one whose operator authorized the check.\n"
            "Start with wsgator --help or the local demo: wsgator lab\n"
            "Source and documentation: https://github.com/CanisLegatus/wsGator\n",
        )
    with zipfile.ZipFile(output) as z:
        assert z.testzip() is None
        assert z.namelist() == [program, "LICENSE", "README.txt"]
    with output.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    output.with_suffix(".zip.sha256").write_text(f"{digest}  {output.name}\n", encoding="ascii")
    print(output.name)


if __name__ == "__main__":
    main()
