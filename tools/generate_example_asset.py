#!/usr/bin/env python3
"""Rebuild the tiny deterministic WAV used by examples/first-pulse."""

from __future__ import annotations

import argparse
import math
import struct
import wave
from pathlib import Path


def render(path: Path) -> None:
    sample_rate = 24_000
    frame_count = 3_000
    path.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(path), "wb") as output:
        output.setnchannels(1)
        output.setsampwidth(2)
        output.setframerate(sample_rate)
        frames = bytearray()
        for index in range(frame_count):
            time = index / sample_rate
            envelope = math.exp(-38.0 * time)
            tone = 0.68 * math.sin(2.0 * math.pi * 880.0 * time)
            overtone = 0.22 * math.sin(2.0 * math.pi * 1_347.0 * time)
            sample = max(-1.0, min(1.0, envelope * (tone + overtone)))
            frames.extend(struct.pack("<h", round(sample * 32_767)))
        output.writeframes(frames)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "output",
        nargs="?",
        type=Path,
        default=Path("examples/first-pulse/assets/glass-hit.wav"),
    )
    arguments = parser.parse_args()
    render(arguments.output)


if __name__ == "__main__":
    main()
