#!/usr/bin/env python3
"""End-to-end U13 check: project mapping + 3D-originated application edits."""

from __future__ import annotations

import json
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(*arguments: str, cwd: Path = ROOT) -> subprocess.CompletedProcess[str]:
    completed = subprocess.run(
        arguments,
        cwd=cwd,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if completed.returncode != 0:
        raise SystemExit(
            "[editable-3d-check] command failed\n"
            f"command: {' '.join(arguments)}\n"
            f"exit: {completed.returncode}\n"
            f"stdout:\n{completed.stdout}\n"
            f"stderr:\n{completed.stderr}"
        )
    return completed


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def api(url: str, path: str, body: dict[str, object] | None = None) -> dict[str, object]:
    data = None if body is None else json.dumps(body).encode("utf-8")
    request = urllib.request.Request(
        url + path,
        data=data,
        method="GET" if body is None else "POST",
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=3) as response:
        result = json.loads(response.read().decode("utf-8"))
    if not result.get("ok"):
        raise SystemExit(f"[editable-3d-check] API failed for {path}: {result}")
    return result


def wait_ready(url: str, process: subprocess.Popen[str]) -> dict[str, object]:
    deadline = time.monotonic() + 30
    last_error = "not attempted"
    while time.monotonic() < deadline:
        if process.poll() is not None:
            stdout, stderr = process.communicate()
            raise SystemExit(
                "[editable-3d-check] editor exited before ready\n"
                f"stdout:\n{stdout}\nstderr:\n{stderr}"
            )
        try:
            return api(url, "/api/project")
        except (OSError, urllib.error.URLError, json.JSONDecodeError) as error:
            last_error = str(error)
            time.sleep(0.1)
    raise SystemExit(f"[editable-3d-check] editor did not become ready: {last_error}")


def main() -> int:
    run("cargo", "test", "--quiet", "-p", "mcore-view3d", "-p", "mcore-application", "-p", "mcore-editor")

    with tempfile.TemporaryDirectory(prefix="mcore-u13-") as temporary:
        project = Path(temporary) / "project"
        shutil.copytree(ROOT / "examples/first-pulse", project)
        port = free_port()
        url = f"http://127.0.0.1:{port}"
        process = subprocess.Popen(
            [
                "cargo",
                "run",
                "--quiet",
                "-p",
                "mcore-cli",
                "--",
                "editor",
                str(project),
                "--port",
                str(port),
                "--no-open",
            ],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
        try:
            body = wait_ready(url, process)
            snapshot = body["project"]
            tracks = snapshot["tracks"]
            if not tracks:
                raise SystemExit("[editable-3d-check] example has no tracks")
            track_id = tracks[0]["id"]
            materialized = api(
                url,
                "/api/command",
                {
                    "revision": snapshot["revision"],
                    "type": "materialize_track",
                    "track_id": track_id,
                },
            )
            snapshot = materialized["project"]
            created = materialized["result"]["created_track_id"]
            track = next(item for item in snapshot["tracks"] if item["id"] == created)
            event = track["notes"][0]
            event_id = event["id"]

            mapping = api(
                url,
                "/api/view3d",
                {"property": "x", "parameter": "duration"},
            )["view3d"]
            if mapping["x"] != "duration":
                raise SystemExit("[editable-3d-check] view mapping was not updated")

            revision = snapshot["revision"]
            edits = (
                ("set_event_position", {"numerator": 1, "denominator": 3}),
                ("set_event_degree", {"degree": 7}),
                ("set_event_duration", {"numerator": 3, "denominator": 8}),
                ("set_event_velocity", {"numerator": 3, "denominator": 5}),
                ("set_event_pan", {"numerator": 1, "denominator": 4}),
            )
            for command, fields in edits:
                changed = api(
                    url,
                    "/api/command",
                    {"revision": revision, "type": command, "event_id": event_id, **fields},
                )
                snapshot = changed["project"]
                revision = snapshot["revision"]

            api(url, "/api/command", {"revision": revision, "type": "save"})
            saved_mapping = (project / "view3d.mcore").read_text(encoding="utf-8")
            if "x = duration" not in saved_mapping or "color = duration" not in saved_mapping:
                raise SystemExit("[editable-3d-check] project-local view3d mapping did not persist")
            score = (project / "score/main.mcore").read_text(encoding="utf-8")
            required = (" at 1 / 3 ", "note(7,", "duration: 3 / 8", "velocity: 3 / 5", "pan: 1 / 4")
            missing = [fragment for fragment in required if fragment not in score]
            if missing:
                raise SystemExit(f"[editable-3d-check] saved score lacks edits: {missing}")
            run("cargo", "run", "--quiet", "-p", "mcore-cli", "--", "check", str(project))
            api(url, "/api/shutdown", {})
            process.wait(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
            stdout, stderr = process.communicate()
            if process.returncode not in (0, -9):
                raise SystemExit(
                    "[editable-3d-check] editor process failed\n"
                    f"stdout:\n{stdout}\nstderr:\n{stderr}"
                )

    print("[editable-3d-check] OK: persisted mapping, single-event identity, exact 3D edits, save/reload")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
