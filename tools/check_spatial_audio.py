#!/usr/bin/env python3
"""Exercise every U16 decoder through the normal offline engine/WAV path."""

from __future__ import annotations

import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / "examples" / "spatial-orbit"
EXPECTED_CHANNELS = {
    "stereo": 2,
    "binaural": 2,
    "ambisonic-foa": 4,
    "surround-5.1": 6,
}


def run(*arguments: str) -> subprocess.CompletedProcess[str]:
    completed = subprocess.run(
        arguments,
        cwd=ROOT,
        check=False,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if completed.returncode != 0:
        command = " ".join(arguments)
        raise RuntimeError(
            f"command failed with exit code {completed.returncode}: {command}\n"
            f"stdout:\n{completed.stdout}\n"
            f"stderr:\n{completed.stderr}"
        )
    return completed


def wav_channels(path: Path) -> int:
    data = path.read_bytes()
    if len(data) < 24 or data[:4] != b"RIFF" or data[8:12] != b"WAVE":
        raise RuntimeError(f"not a classic RIFF/WAV file: {path}")
    return struct.unpack_from("<H", data, 22)[0]


def main() -> int:
    run("cargo", "run", "--quiet", "-p", "mcore-cli", "--", "check", str(EXAMPLE))
    probe = run(
        "cargo",
        "run",
        "--quiet",
        "-p",
        "mcore-cli",
        "--",
        "probe",
        str(EXAMPLE),
        "--sample-rate",
        "8000",
        "--block-size",
        "64",
        "--voices",
        "16",
    )
    if "4 channel(s)" not in probe.stdout:
        raise RuntimeError(f"headless FOA probe omitted channel count: {probe.stdout!r}")
    checksums: dict[str, bytes] = {}
    with tempfile.TemporaryDirectory(prefix="mcore-spatial-check-") as temporary:
        root = Path(temporary) / "project"
        shutil.copytree(EXAMPLE, root)
        manifest = root / "spatial.mcore"
        original = manifest.read_text(encoding="utf-8")
        for decoder, channels in EXPECTED_CHANNELS.items():
            lines = original.splitlines()
            lines[1] = f"decoder {decoder}"
            manifest.write_text("\n".join(lines) + "\n", encoding="utf-8")
            output = root / f"{decoder}.wav"
            completed = run(
                "cargo",
                "run",
                "--quiet",
                "-p",
                "mcore-cli",
                "--",
                "render",
                str(root),
                "--output",
                str(output),
                "--sample-rate",
                "8000",
                "--block-size",
                "64",
                "--voices",
                "16",
                "--format",
                "float32",
                "--force",
            )
            actual = wav_channels(output)
            if actual != channels:
                raise RuntimeError(
                    f"decoder {decoder} wrote {actual} channel(s), expected {channels}"
                )
            payload = output.read_bytes()[56:]
            if not payload or not any(payload):
                raise RuntimeError(f"decoder {decoder} produced an empty audio payload")
            checksums[decoder] = payload[:4096]
            if decoder == "surround-5.1":
                samples = struct.iter_unpack("<6f", payload)
                if any(abs(frame[3]) > 1e-12 for frame in samples):
                    raise RuntimeError("surround-5.1 LFE channel is not silent")
            if f"{channels} channel(s)" not in completed.stdout:
                raise RuntimeError(
                    f"CLI report omitted channel count for {decoder}: {completed.stdout!r}"
                )

    if checksums["stereo"] == checksums["binaural"]:
        raise RuntimeError("stereo and binaural decoders produced identical leading payloads")
    print("[spatial-audio-check] stereo, binaural, FOA, and 5.1 decoders passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
