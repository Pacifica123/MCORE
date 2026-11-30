#!/usr/bin/env python3
"""Native CLI witnesses; stdlib only. Use the same project at two block sizes."""
import json
import math
import re
import subprocess
import sys
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]

def run(*args):
    result = subprocess.run(["cargo", "run", "--quiet", "-p", "mcore-cli", "--", *map(str,args)],cwd=ROOT,capture_output=True,text=True)
    assert result.returncode == 0, (result.stdout,result.stderr)
    return result.stdout

def check(kind):
    if kind == "pulse":
        project,topic,notes = "language-pulse","builtin.pulse",2
        topics = [topic,"builtin.heterodyne","curve","par"]
    elif kind == "graph":
        project,topic,notes = "language-dsp","builtin.graph",3
        topics = [topic]
    else:
        raise ValueError(kind)
    for topic in topics:
        assert json.loads(run("describe",topic))["constructs"][0]["name"] == topic
    path = ROOT / "examples" / project
    assert json.loads(run("check",path,"--json"))["ok"]
    checksums=[]
    for block in (127,256):
        output=run("probe",path,"--sample-rate",48000,"--block-size",block,"--voices",8)
        line=next(line for line in output.splitlines() if line.startswith("HEADLESS "))
        m=re.search(r"peak (\S+), rms (\S+), started (\d+) note\(s\), stolen (\d+) voice\(s\).*checksum ([0-9a-f]+)$",line)
        assert m,line
        peak,rms=map(float,m.group(1,2))
        assert math.isfinite(peak) and math.isfinite(rms) and 0.0001 < peak <= 1 and 0 < rms <= peak,line
        assert int(m.group(3)) == notes and int(m.group(4)) == 0,line
        checksums.append(m.group(5))
    assert len(set(checksums)) == 1,checksums
    print(f"{kind}: native headless render, event count, finite output, block determinism PASS")

if __name__ == "__main__":
    check(sys.argv[1])
