#!/usr/bin/env python3
"""Render PKGBUILD and .SRCINFO for an existing wsGator release."""
import argparse
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
REPO = "CanisLegatus/wsGator"


def gh(*args):
    return json.loads(subprocess.check_output(["gh", "api", *args], text=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version")
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    if not re.fullmatch(r"\d+\.\d+\.\d+", args.version):
        parser.error("expected a stable version such as 0.21.0")

    release = gh(f"repos/{REPO}/releases/tags/v{args.version}")
    commit = gh(f"repos/{REPO}/commits/v{args.version}")["sha"]
    asset_name = f"wsgator-{args.version}-linux-x86_64.zip"
    asset = next((asset for asset in release["assets"] if asset["name"] == asset_name), None)
    digest = asset.get("digest", "") if asset else ""
    if release["draft"] or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest):
        parser.error(f"release lacks a published {asset_name} with a SHA-256 digest")

    for package, variant in [("wsgator", "source"), ("wsgator-bin", "binary")]:
        target = args.output / package
        target.mkdir(parents=True, exist_ok=True)
        template = (ROOT / f"packaging/aur/PKGBUILD.{variant}").read_text()
        recipe = template.replace("@VERSION@", args.version).replace("@COMMIT@", commit)
        recipe = recipe.replace("@DIGEST@", digest.removeprefix("sha256:"))
        (target / "PKGBUILD").write_text(recipe)
        srcinfo = subprocess.check_output(["makepkg", "--printsrcinfo"], cwd=target, text=True)
        (target / ".SRCINFO").write_text(srcinfo)
        print(target)


if __name__ == "__main__":
    main()
