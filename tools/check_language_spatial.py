#!/usr/bin/env python3
"""Native L7 witness: motion changes stereo geometry, distance changes energy."""
import array
import math
import re
import subprocess
import sys
import tempfile
import wave
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]
PROJECT = ROOT / "examples/language-motion"

def run(*args):
    proc = subprocess.run(["cargo", "run", "--quiet", "-p", "mcore-cli", "--", *map(str,args)], cwd=ROOT, capture_output=True, text=True)
    assert proc.returncode == 0, (proc.stdout, proc.stderr)
    return proc.stdout

if __name__ == "__main__":
    hashes = []
    for block in (127,256):
        line = next(x for x in run("probe",PROJECT,"--sample-rate",48000,"--block-size",block).splitlines() if x.startswith("HEADLESS "))
        match = re.search(r"checksum ([0-9a-f]+)$",line)
        assert match,line
        hashes.append(match.group(1))
    assert hashes[0] == hashes[1], hashes
    with tempfile.TemporaryDirectory(prefix="mcore-motion-") as tmp:
        out = Path(tmp)/"motion.wav"
        run("render", PROJECT, "--output",out,"--format","pcm16","--sample-rate",48000,"--block-size",256)
        with wave.open(str(out),"rb") as wav:
            assert wav.getnchannels() == 2 and wav.getsampwidth() == 2
            rate=wav.getframerate()
            def rms(a,b):
                wav.setpos(int(a*rate)); samples=array.array("h",wav.readframes(int((b-a)*rate)))
                if sys.byteorder != "little": samples.byteswap()
                return [math.sqrt(sum(x*x for x in samples[c::2])/len(samples[c::2])) for c in (0,1)]
            l,r=rms(.5,1.5); assert l>1.2*r>0,(l,r)
            l2,r2=rms(4.05,4.35); assert r2>1.2*l2>0,(l2,r2)
            l3,r3=rms(5.75,6.0); assert math.hypot(l3,r3)<0.6*math.hypot(l2,r2),(l3,r3)
    print("L7: native motion, distance attenuation, and block determinism PASS")
