#!/usr/bin/env python3
"""Render the three dry violin controls using MCORE itself; preserve absolute level."""
import argparse
import array
import json
import math
from pathlib import Path
import subprocess
import sys
import wave

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / "examples/violin-lab"
RATE = 48000
VARIANTS = ("p4", "p5-neutral", "p5-expressive")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/violin-lab")
    parser.add_argument("--block-size", type=int, default=256)
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    phrases = json.loads((LAB / "phrases.json").read_text())["phrases"]
    results = {}
    cli = ["cargo", "run", "--locked", "--release", "--quiet", "-p", "mcore-cli", "--"]
    for variant in VARIANTS:
        project = LAB / variant
        path = output / f"{variant}.wav"
        subprocess.run(cli + ["check", str(project)], cwd=ROOT, check=True)
        subprocess.run(cli + ["render", str(project), "--sample-rate", str(RATE), "--block-size", str(args.block_size),
                              "--voices", "32", "--tail-frames", str(RATE), "--format", "pcm16", "--output", str(path), "--force"], cwd=ROOT, check=True)
        with wave.open(str(path)) as f:
            assert f.getframerate() == RATE and f.getnchannels() == 2 and f.getsampwidth() == 2
            samples = array.array("h")
            samples.frombytes(f.readframes(f.getnframes()))
        if sys.byteorder != "little":
            samples.byteswap()
        peak = max(abs(x) for x in samples)
        per_phrase = {}
        for phrase in phrases:
            start = int(phrase["start_beats"] * RATE * 3 // 5) * 2
            end = int((phrase["start_beats"] + phrase["duration_beats"]) * RATE * 3 // 5) * 2
            segment = samples[start:end]
            per_phrase[phrase["name"]] = math.sqrt(sum(x*x for x in segment) / max(1,len(segment))) / 32768
        results[variant] = {"frames": len(samples)//2, "peak_pcm16": peak,
                            "full_scale_samples": sum(x in (-32768,32767) for x in samples), "phrase_rms": per_phrase}
    assert len({v["frames"] for v in results.values()}) == 1, "A/B timeline changed"
    (output / "metrics.json").write_text(json.dumps(results, indent=2) + "\n")
    print(output)


if __name__ == "__main__":
    main()
