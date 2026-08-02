#!/usr/bin/env python3
"""End-to-end contract check for the normative offline WAV render."""

from __future__ import annotations

import struct
import subprocess
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
PROJECT = "examples/first-pulse"
TIMELINE_FRAMES = 302_000
FLOAT_FILE_BYTES = 2_416_056
FLOAT_CHECKSUM = "d49e33535e965a09"


def run_render(output: Path, *options: str, expect_success: bool = True) -> str:
    process = subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "-p",
            "mcore-cli",
            "--",
            "render",
            PROJECT,
            "--output",
            str(output),
            "--sample-rate",
            "48000",
            "--block-size",
            "256",
            "--voices",
            "64",
            *options,
        ],
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if expect_success and process.returncode != 0:
        raise SystemExit(
            "[offline-render-check] render failed:\n"
            + process.stdout
            + process.stderr
        )
    if not expect_success and process.returncode == 0:
        raise SystemExit("[offline-render-check] expected render failure")
    return process.stdout + process.stderr


def u16(data: bytes, offset: int) -> int:
    return struct.unpack_from("<H", data, offset)[0]


def u32(data: bytes, offset: int) -> int:
    return struct.unpack_from("<I", data, offset)[0]


def check_float32(directory: Path) -> None:
    first = directory / "first-f32.wav"
    second = directory / "second-f32.wav"
    output = run_render(first, "--format", "float32")
    run_render(second, "--format", "float32")
    first_bytes = first.read_bytes()
    second_bytes = second.read_bytes()

    assert first_bytes == second_bytes
    assert len(first_bytes) == FLOAT_FILE_BYTES
    assert first_bytes[:4] == b"RIFF"
    assert first_bytes[8:12] == b"WAVE"
    assert first_bytes[12:16] == b"fmt "
    assert u16(first_bytes, 20) == 3
    assert u16(first_bytes, 22) == 2
    assert u32(first_bytes, 24) == 48_000
    assert u16(first_bytes, 34) == 32
    assert first_bytes[36:40] == b"fact"
    assert u32(first_bytes, 44) == TIMELINE_FRAMES
    assert first_bytes[48:52] == b"data"
    assert u32(first_bytes, 52) == TIMELINE_FRAMES * 2 * 4
    assert f"checksum {FLOAT_CHECKSUM}" in output
    assert "started 35 note(s)" in output


def check_pcm16_tail_and_no_clobber(directory: Path) -> None:
    output = directory / "tail-pcm16.wav"
    run_render(output, "--format", "pcm16", "--tail-frames", "256")
    first_bytes = output.read_bytes()

    assert first_bytes[:4] == b"RIFF"
    assert first_bytes[8:12] == b"WAVE"
    assert u16(first_bytes, 20) == 1
    assert u16(first_bytes, 22) == 2
    assert u16(first_bytes, 34) == 16
    assert first_bytes[36:40] == b"data"
    assert u32(first_bytes, 40) == (TIMELINE_FRAMES + 256) * 2 * 2

    audio = first_bytes[44:]
    tail = audio[TIMELINE_FRAMES * 2 * 2 :]
    tail_samples = struct.unpack(f"<{len(tail) // 2}h", tail)
    assert any(tail_samples), "feedback tail was cut to silence"

    error = run_render(
        output,
        "--format",
        "pcm16",
        "--tail-frames",
        "256",
        expect_success=False,
    )
    assert "--force" in error
    assert output.read_bytes() == first_bytes

    run_render(
        output,
        "--format",
        "pcm16",
        "--tail-frames",
        "256",
        "--force",
    )
    assert output.read_bytes() == first_bytes


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="mcore-offline-render-") as directory:
        root = Path(directory)
        check_float32(root)
        check_pcm16_tail_and_no_clobber(root)
    print(
        "[offline-render-check] OK: float32 reproducibility, PCM16 tail, "
        "no-clobber, and force replacement"
    )


if __name__ == "__main__":
    main()
