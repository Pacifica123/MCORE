#!/usr/bin/env python3
"""End-to-end checks for U11 route resolution and U15 live bus capture."""

from __future__ import annotations

import os
import re
import shutil
import struct
import subprocess
import tempfile
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent
PROJECT = "examples/nonlinear-pulse"


def run(*arguments: str, env: dict[str, str] | None = None) -> str:
    process = subprocess.run(
        [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "-p",
            "mcore-cli",
            "--",
            *arguments,
        ],
        cwd=ROOT,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    if process.returncode != 0:
        raise SystemExit(
            "[arrangement-capture-check] command failed:\n" + process.stdout
        )
    return process.stdout


def probe(route: str) -> tuple[str, str]:
    output = run(
        "probe",
        PROJECT,
        "--route",
        route,
        "--sample-rate",
        "48000",
        "--block-size",
        "256",
        "--voices",
        "64",
    )
    checksum = re.search(r"checksum ([0-9a-f]{16})", output)
    if checksum is None:
        raise SystemExit("[arrangement-capture-check] probe omitted checksum")
    return output, checksum.group(1)


def check_routes() -> None:
    full_first, full_checksum = probe("full")
    full_second, repeated_checksum = probe("full")
    sparse, sparse_checksum = probe("sparse")

    assert full_checksum == repeated_checksum
    assert full_first == full_second
    assert full_checksum != sparse_checksum
    assert 'route "full", 4 section visit(s)' in full_first
    assert "14 note(s), frames 0..192000" in full_first
    assert 'route "sparse", 3 section visit(s)' in sparse
    assert "8 note(s), frames 0..144000" in sparse

    with tempfile.TemporaryDirectory(prefix="mcore-arrangement-render-") as directory:
        root = Path(directory)
        full_one = root / "full-one.wav"
        full_two = root / "full-two.wav"
        sparse_wav = root / "sparse.wav"
        for route, output in (
            ("full", full_one),
            ("full", full_two),
            ("sparse", sparse_wav),
        ):
            run(
                "render",
                PROJECT,
                "--route",
                route,
                "--output",
                str(output),
                "--sample-rate",
                "48000",
                "--block-size",
                "256",
                "--voices",
                "64",
            )
        assert full_one.read_bytes() == full_two.read_bytes()
        assert full_one.read_bytes() != sparse_wav.read_bytes()
        assert len(full_one.read_bytes()) == 56 + 192_000 * 8
        assert len(sparse_wav.read_bytes()) == 56 + 144_000 * 8


def check_capture() -> None:
    with tempfile.TemporaryDirectory(prefix="mcore-capture-check-") as directory:
        root = Path(directory)
        project = root / "nonlinear-pulse"
        shutil.copytree(ROOT / PROJECT, project)
        fake_bin = root / "bin"
        fake_bin.mkdir()
        player = fake_bin / "pw-cat"
        player.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "while sys.stdin.buffer.read(65536):\n"
            "    pass\n",
            encoding="utf-8",
        )
        player.chmod(0o755)
        environment = os.environ.copy()
        environment["PATH"] = str(fake_bin) + os.pathsep + environment.get("PATH", "")
        command = [
            "cargo",
            "run",
            "--quiet",
            "--locked",
            "-p",
            "mcore-cli",
            "--",
            "capture-loop",
            str(project),
            "--route",
            "full",
            "--bus",
            "music",
            "--return-bus",
            "master",
            "--clock",
            "main",
            "--beats",
            "1/100",
            "--output",
            "captured-loop.wav",
            "--backend",
            "pipewire",
            "--sample-rate",
            "48000",
            "--block-size",
            "64",
            "--voices",
            "64",
        ]
        process = subprocess.Popen(
            command,
            cwd=ROOT,
            env=environment,
            text=True,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        time.sleep(1.0)
        output, _ = process.communicate("\n", timeout=30)
        if process.returncode != 0:
            raise SystemExit(
                "[arrangement-capture-check] live capture failed:\n" + output
            )

        wav = project / "captured-loop.wav"
        data = wav.read_bytes()
        assert len(data) == 44 + 240 * 8
        assert data[:4] == b"RIFF" and data[8:12] == b"WAVE"
        assert struct.unpack_from("<H", data, 20)[0] == 3
        assert struct.unpack_from("<H", data, 22)[0] == 2
        assert struct.unpack_from("<I", data, 24)[0] == 48_000
        assert "LOOP 240 frame(s)" in output
        assert "sampler asset:captured-loop ready in memory" in output


def main() -> None:
    check_routes()
    check_capture()
    print(
        "[arrangement-capture-check] OK: two deterministic trajectories, "
        "post-fader bus capture, immediate RAM loop, sampler materialization, "
        "and atomic float32 WAV"
    )


if __name__ == "__main__":
    main()
