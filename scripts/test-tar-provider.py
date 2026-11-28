#!/usr/bin/env python3
"""Verify that the locked sccache graph uses the pinned WHP tar crate."""

import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SOURCE = "git+https://github.com/retrochristian5000/Rust-TAR.git?rev="


def main():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-default-features",
         "--format-version", "1"],
        cwd=ROOT, text=True,
    ))
    packages = metadata["packages"]
    tar = [package for package in packages if package["name"] == "tar"]
    if len(tar) != 1:
        raise SystemExit(f"error: expected one tar provider, found {len(tar)}")
    provider = tar[0]
    source = provider.get("source") or ""
    match = re.fullmatch(re.escape(SOURCE) + r"([0-9a-f]{40})#\1", source)
    if not match:
        raise SystemExit(f"error: tar provider is not pinned to WHP Rust-TAR: {source}")
    roots = [package for package in packages
             if package["name"] == "sccache"
             and package["id"] in metadata["workspace_members"]]
    if len(roots) != 1:
        raise SystemExit("error: expected one sccache workspace package")
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    if provider["id"] not in nodes[roots[0]["id"]]["dependencies"]:
        raise SystemExit("error: pinned tar is not a direct resolved sccache dependency")
    print(f"verified tar {provider['version']} at {match.group(1)}")


if __name__ == "__main__":
    main()
