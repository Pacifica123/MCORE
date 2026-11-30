#!/usr/bin/env python3
"""L11 native equivalence witness, not a model benchmark."""
import json
import tempfile
from pathlib import Path
from check_language_generative import run, checksum

HEADER = """tuning t = edo(19, period: 2, reference: 440 Hz)
clock c = tempo(120 bpm) * meter(4/4)
instrument i = builtin.sine()
bus master = master(gain: 1/8)
track p(clock: c, tuning: t, instrument: i) -> master {
"""
MANIFEST = '''format = "mcore-project"
format_version = 0
project_id = "project:l11-witness"
title = "L11 equivalent expansion"
entry = "score/main.mcore"
deterministic_seed = 42
'''
BODY = "play choose(42, 4, note(0, duration: 1/8), note(7, duration: 1/16)) play par(note(3, duration: 1/8), note(11, duration: 1/4)) play rest(duration: 1/16)\n"


def make(root, name, body):
    p = root / name
    (p / "score").mkdir(parents=True)
    (p / "mcore.toml").write_text(MANIFEST)
    (p / "score/main.mcore").write_text(HEADER + body + "}\n")
    assert json.loads(run("check", p, "--json"))["ok"]
    return p


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="mcore-l11-") as tmp:
        root = Path(tmp)
        compact = make(root, "compact", "for j in 0..8 { for k in 0..3 { " + BODY + " } }\n")
        explicit = make(root, "explicit", BODY * 24)
        a = checksum(compact, 127)
        b = checksum(explicit, 256)
        assert a == b and a[0] == 144, (a, b)
        assert json.loads(run("analyze", compact))["metrics"] == json.loads(run("analyze", explicit))["metrics"]
    print("L11: compact/explicit native checksum, count and audio metrics equivalent PASS")
