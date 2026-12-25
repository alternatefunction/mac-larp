"""Collects the licenses of everything mac larp is built from into one file, which the installer brings along.

usage: python tools/licenses.py OUT
"""
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = ("license", "licence", "copying", "unlicense", "notice")

command = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"]
data = subprocess.run(command, cwd=ROOT, check=True, capture_output=True).stdout
packages = sorted((p for p in json.loads(data)["packages"] if p["source"]), key=lambda p: p["name"])


def texts(p):
    folder = Path(p["manifest_path"]).parent
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NAMES))
    return [f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip() for f in files]


found = {p["id"]: texts(p) for p in packages}
# Some packages only name their license; its text is the same wherever it comes from.
known = {
    "Apache-2.0": next(t for v in found.values() for t in v if "TERMS AND CONDITIONS FOR USE" in t and "END OF TERMS" in t),
    "BSL-1.0": next(t for v in found.values() for t in v if t.startswith("Boost Software License")),
}
groups = {}
for p in packages:
    mine = found[p["id"]] or [t for name, t in known.items() if name in p["license"]][:1]
    if not mine:
        sys.exit(f"{p['name']} has no license text ({p['license']})")
    for t in mine:
        key = re.sub(r"\s+", " ", t)
        groups.setdefault(key, (t, []))[1].append(f"{p['name']} {p['version']} ({p['license']})")

line = "=" * 80
out = ["mac larp", "", (ROOT / "LICENSE").read_text(encoding="utf-8").strip(), "", line, ""]
out += ["mac larp is built from the packages below. Each is followed by its license.", ""]
for text, who in sorted(groups.values(), key=lambda g: g[1]):
    out += [line, *who, "-" * 80, text, ""]
Path(sys.argv[1]).write_text("\n".join(out), encoding="utf-8", newline="\r\n")
print(f"{len(packages)} packages, {len(groups)} license texts")
