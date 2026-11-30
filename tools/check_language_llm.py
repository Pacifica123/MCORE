#!/usr/bin/env python3
"""Native L0 command contract; no third-party Python dependencies."""
import json
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def run(*args):
    return subprocess.run(
        ["cargo", "run", "--quiet", "-p", "mcore-cli", "--", *map(str, args)],
        cwd=ROOT, capture_output=True, text=True, check=False,
    )


def result(*args, ok=True):
    proc = run(*args)
    assert (proc.returncode == 0) == ok, (proc.returncode, proc.stdout, proc.stderr)
    return json.loads(proc.stdout)


def main():
    schema = result("describe")
    assert schema["schema_version"] == 1
    assert schema["limits"]["repeat"] == 10000
    assert len({item["name"] for item in schema["constructs"]}) == len(schema["constructs"])
    assert result("describe", "note", "--json")["constructs"][0]["name"] == "note"
    synth = result("describe", "builtin.synth")["constructs"][0]
    assert any(f["name"] == "harmonics" and f["max"] == 32 for f in synth["fields"])
    assert run("describe", "nonexistent").returncode != 0
    assert result("check", ROOT / "examples/first-pulse", "--json")["ok"]
    with tempfile.TemporaryDirectory(prefix="mcore-llm-") as tmp:
        path = Path(tmp) / 'missing "quoted"'
        failure = result("check", path, "--json", ok=False)
        assert not failure["ok"]
        diag = failure["diagnostics"][0]
        assert diag["code"] == "MCP001"
        assert diag["range"]["path"] == str(path)
    print("L0 language discovery and JSON diagnostics: PASS")


if __name__ == "__main__":
    main()
