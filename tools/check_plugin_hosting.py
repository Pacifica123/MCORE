#!/usr/bin/env python3
"""Exercise the isolated CLAP process protocol and fail-open project path."""

from __future__ import annotations

import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MAGIC = b"MCPG"
VERSION = 1
PROCESS = 1
RESET = 2
STOP = 3
OK = 0
HEADER = struct.Struct("<4sBBHQQII")


def fail(message: str) -> None:
    raise SystemExit(f"[plugin-hosting-check] {message}")


def run(*args: str) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        args,
        cwd=ROOT,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if result.returncode != 0:
        fail(
            f"command failed ({result.returncode}): {' '.join(args)}\n"
            f"stdout:\n{result.stdout}\nstderr:\n{result.stderr}"
        )
    return result


def write_header(stream, kind: int, generation: int, sequence: int, frames: int) -> None:
    stream.write(HEADER.pack(MAGIC, VERSION, kind, 0, generation, sequence, frames, OK))


def read_exact(stream, size: int) -> bytes:
    chunks = bytearray()
    while len(chunks) < size:
        chunk = stream.read(size - len(chunks))
        if not chunk:
            fail("plugin host closed its protocol stream")
        chunks.extend(chunk)
    return bytes(chunks)


def read_header(stream) -> tuple[int, int, int, int, int]:
    magic, version, kind, reserved, generation, sequence, frames, status = HEADER.unpack(
        read_exact(stream, HEADER.size)
    )
    if magic != MAGIC or version != VERSION or reserved != 0:
        fail("plugin host returned an invalid protocol header")
    return kind, generation, sequence, frames, status


def check_host(host: Path, plugin: Path) -> None:
    process = subprocess.Popen(
        [
            str(host),
            "serve",
            "--format",
            "clap",
            "--plugin",
            str(plugin),
            "--id",
            "org.mcore.reference-gain",
            "--sample-rate",
            "48000",
            "--block-size",
            "4",
        ],
        cwd=ROOT,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    assert process.stdin is not None and process.stdout is not None
    ready = process.stdout.readline().decode("utf-8", errors="replace").strip()
    if ready != "READY":
        stderr = process.stderr.read().decode("utf-8", errors="replace") if process.stderr else ""
        fail(f"plugin host did not become ready: {ready!r}; stderr={stderr!r}")

    write_header(process.stdin, RESET, 1, 0, 0)
    process.stdin.flush()
    if read_header(process.stdout) != (RESET, 1, 0, 0, OK):
        fail("plugin host reset response differs from the request")

    left = (1.0, -2.0, 0.5, 4.0)
    right = (-1.0, 2.0, -0.5, -4.0)
    write_header(process.stdin, PROCESS, 1, 7, len(left))
    process.stdin.write(struct.pack("<4f", *left))
    process.stdin.write(struct.pack("<4f", *right))
    process.stdin.flush()
    if read_header(process.stdout) != (PROCESS, 1, 7, 4, OK):
        fail("plugin host process response differs from the request")
    actual_left = struct.unpack("<4f", read_exact(process.stdout, 16))
    actual_right = struct.unpack("<4f", read_exact(process.stdout, 16))
    expected_left = tuple(sample * 0.5 for sample in left)
    expected_right = tuple(sample * 0.5 for sample in right)
    if actual_left != expected_left or actual_right != expected_right:
        fail(f"reference CLAP gain mismatch: {actual_left!r}, {actual_right!r}")

    write_header(process.stdin, STOP, 0, 0, 0)
    process.stdin.flush()
    process.stdin.close()
    if process.wait(timeout=5) != 0:
        fail("plugin host did not stop cleanly")


def main() -> None:
    host_source = (ROOT / "crates/mcore-plugin-host/src/main.rs").read_text(encoding="utf-8")
    if "Symbol<'_, ClapPluginEntry>" in host_source:
        fail("libloading cannot materialize the non-pointer-sized clap_entry struct")
    if "Symbol<'_, *const ClapPluginEntry>" not in host_source:
        fail("plugin host does not load the clap_entry static through its symbol address")

    if not sys.platform.startswith("linux"):
        print("plugin hosting integration check is Linux-only")
        return
    run("cargo", "build", "--quiet", "-p", "mcore-plugin-host", "-p", "mcore-reference-clap")
    host = ROOT / "target/debug/mcore-plugin-host"
    plugin = ROOT / "target/debug/libmcore_reference_clap.so"
    if not host.is_file() or not plugin.is_file():
        fail("Cargo did not produce the expected host/reference CLAP artifacts")
    check_host(host, plugin)

    integration_root = ROOT / "target/plugin-hosting-check"
    if integration_root.exists():
        shutil.rmtree(integration_root)
    shutil.copytree(ROOT / "examples/plugin-fail-open", integration_root)
    plugin_directory = integration_root / "plugins"
    plugin_directory.mkdir()
    shutil.copy2(plugin, plugin_directory / "reference.clap")
    (integration_root / "plugins.mcore").write_text(
        'plugin reference clap "plugins/reference.clap" '
        '"org.mcore.reference-gain"\n',
        encoding="utf-8",
    )
    active = run(
        "cargo",
        "run",
        "--quiet",
        "-p",
        "mcore-cli",
        "--",
        "probe",
        str(integration_root),
        "--sample-rate",
        "48000",
        "--block-size",
        "256",
        "--voices",
        "16",
    )
    active_counts = re.search(
        r"plugin processed/bypassed/failed (\d+)/(\d+)/(\d+)",
        active.stdout,
    )
    if active_counts is None:
        fail("offline engine omitted active plugin numerical diagnostics")
    processed, bypassed, failed = map(int, active_counts.groups())
    if processed == 0 or bypassed != 0 or failed != 0:
        fail(
            "offline engine did not process every reference CLAP block: "
            f"{processed}/{bypassed}/{failed}"
        )

    checked = run(
        "cargo",
        "run",
        "--quiet",
        "-p",
        "mcore-cli",
        "--",
        "check",
        "examples/plugin-fail-open",
    )
    if "missing; fail-open bypass" not in checked.stdout:
        fail("missing plugin was not reported as a fail-open bypass")
    probed = run(
        "cargo",
        "run",
        "--quiet",
        "-p",
        "mcore-cli",
        "--",
        "probe",
        "examples/plugin-fail-open",
        "--sample-rate",
        "48000",
        "--block-size",
        "256",
        "--voices",
        "16",
    )
    if "plugin processed/bypassed/failed" not in probed.stdout:
        fail("headless path omitted plugin numerical diagnostics")
    print("plugin hosting integration check passed")


if __name__ == "__main__":
    main()
