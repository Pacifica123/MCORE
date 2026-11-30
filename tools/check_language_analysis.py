#!/usr/bin/env python3
"""L9 native end-to-end witness; only Python standard library."""
import json
import math
import shutil
import subprocess
import tempfile
from pathlib import Path
ROOT=Path(__file__).resolve().parents[1]
PROJECT=ROOT/"examples/language-motion"

def run(*args, ok=True):
    proc=subprocess.run(["cargo","run","--quiet","-p","mcore-cli","--",*map(str,args)],cwd=ROOT,text=True,capture_output=True)
    assert (proc.returncode==0)==ok,(proc.stdout,proc.stderr)
    data=json.loads(proc.stdout)
    assert data["ok"]==ok,data
    return data

if __name__=="__main__":
    a=run("analyze",PROJECT,"--assert","--block-size",127)
    b=run("analyze",PROJECT,"--assert","--block-size",256)
    assert a["metrics"]==b["metrics"],(a,b)
    m=a["metrics"]
    assert a["channels"]==2 and a["to_frame"]==384000,a
    assert m["started_notes"]==1 and m["rms"]>0 and m["nonfinite_samples"]==0,m
    assert abs(sum(m[key] for key in ("low_fraction","mid_fraction","high_fraction"))-1)<1e-8,m
    near=run("analyze",PROJECT,"--range","0.5s..1.5s")
    far=run("analyze",PROJECT,"--range","5s..6s")
    assert near["metrics"]["duration_s"]==1 and far["metrics"]["rms"]<near["metrics"]["rms"],(near,far)
    with tempfile.TemporaryDirectory(prefix="mcore-l9-") as tmp:
        p=Path(tmp)/"project";shutil.copytree(PROJECT,p)
        (p/"assertions.mcore").write_text("assert peak < 0\nassert nonfinite_samples == 0\n")
        bad=run("analyze",p,"--assert",ok=False)
        assert [i["pass"] for i in bad["assertions"]]==[False,True],bad
        (p/"assertions.mcore").write_text("assert unknown == 0\n")
        bad=run("analyze",p,"--assert",ok=False)
        assert bad["diagnostics"] and bad["metrics"] is None,bad
    print("L9: native metrics, range, block determinism, assertions and failure JSON PASS")
