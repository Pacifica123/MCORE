#!/usr/bin/env python3
"""Native L10 witness. Standard library only."""
import json
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "examples/language-generative"


def run(*args):
    proc = subprocess.run(["cargo", "run", "--quiet", "-p", "mcore-cli", "--", *map(str, args)], cwd=ROOT, text=True, capture_output=True)
    assert proc.returncode == 0, (proc.stdout, proc.stderr)
    return proc.stdout


def checksum(project, block):
    output = run("probe", project, "--sample-rate", 48000, "--block-size", block, "--voices", 64)
    line = next(line for line in output.splitlines() if line.startswith("HEADLESS "))
    match = re.search(r"started (\d+) note\(s\), stolen (\d+) voice\(s\).*checksum ([0-9a-f]+)$", line)
    assert match and int(match.group(2)) == 0, line
    return int(match.group(1)), match.group(3)


if __name__ == "__main__":
    for name in ("euclidean", "walk", "choose", "markov"):
        assert json.loads(run("describe", name))["constructs"][0]["name"] == name
    assert json.loads(run("check", PROJECT, "--json"))["ok"]
    report = json.loads(run("analyze", PROJECT, "--assert"))
    assert report["ok"] and all(a["pass"] for a in report["assertions"]), report
    count, first = checksum(PROJECT, 127)
    assert 60 <= count <= 72, count
    assert (count, first) == checksum(PROJECT, 256)
    print("L10: discovery, native render, bounded event count, assertions and block determinism PASS")
