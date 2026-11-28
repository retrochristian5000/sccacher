#!/usr/bin/env python3
"""Verify that the locked workspace shares the WHP stable libc provider."""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = "git+https://github.com/retrochristian5000/libc-RUST.git?rev="


def main():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-default-features",
         "--format-version", "1"],
        cwd=ROOT, text=True,
    ))
    packages = metadata["packages"]
    providers = [package for package in packages if package["name"] == "libc"]
    if len(providers) != 1:
        raise SystemExit(f"error: expected one libc provider, found {len(providers)}")
    provider = providers[0]
    source = provider.get("source") or ""
    match = re.fullmatch(re.escape(SOURCE) + r"([0-9a-f]{40})#\1", source)
    if not match or not re.fullmatch(r"0\.2\.\d+", provider["version"]):
        raise SystemExit(f"error: expected pinned WHP libc 0.2: {source}")
    roots = [package for package in packages
             if package["name"] == "sccache"
             and package["id"] in metadata["workspace_members"]]
    if len(roots) != 1:
        raise SystemExit("error: expected one sccache workspace package")
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    for name in ("sccache", "tar"):
        consumers = roots if name == "sccache" else [
            package for package in packages if package["name"] == name]
        if len(consumers) != 1:
            raise SystemExit(f"error: expected one {name} package")
        if provider["id"] not in nodes[consumers[0]["id"]]["dependencies"]:
            raise SystemExit(f"error: {name} does not resolve to the shared libc")
    # Rustix can use a raw Linux backend, so only require libc when the
    # resolved Rustix package actually has an active libc edge.
    libc_ids = {package["id"] for package in providers}
    for package in packages:
        if package["name"] == "rustix":
            for dependency in nodes[package["id"]]["deps"]:
                if dependency["name"] == "libc" and dependency["pkg"] not in libc_ids:
                    raise SystemExit("error: Rustix has an unexpected libc provider")
    print(f"verified shared libc {provider['version']} at {match.group(1)}")


if __name__ == "__main__":
    main()
