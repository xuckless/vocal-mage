"""Print the license texts of every Rust crate a build may contain, for the packages that ship binaries."""

import json
import subprocess
import sys
from pathlib import Path

NAMES = ("LICEN", "COPYING", "NOTICE", "UNLICENSE")

command = ["cargo", "metadata", "--locked", "--format-version", "1"]
packages = json.loads(subprocess.run(command, check=True, capture_output=True).stdout)["packages"]

holders: dict[str, list[str]] = {}
without = []
for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
    if package["source"] is None:
        continue  # ours, or vendored with its LICENSE
    name = f"{package['name']} {package['version']} ({package['license']}) {package['repository'] or ''}".strip()
    folder = Path(package["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.upper().startswith(NAMES))
    for file in files:
        holders.setdefault(file.read_text("utf-8", "replace").strip(), []).append(name)
    if not files:
        without.append(name)

sys.stdout.reconfigure(encoding="utf-8", newline="\n")
print("vocal-mage contains these Rust crates. TinyASR is Apache-2.0: see LICENSE.\n")
print("Published without a license file, under the license named:\n" + "\n".join(without))
for text, names in holders.items():
    print("\n" + "=" * 80 + "\n" + "\n".join(dict.fromkeys(names)) + "\n" + "-" * 80 + "\n" + text)
