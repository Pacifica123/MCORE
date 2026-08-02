#!/usr/bin/env python3
"""End-to-end check for U10, U08, and U14 through the public local API."""

from __future__ import annotations

import json
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent


def free_port() -> int:
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return int(listener.getsockname()[1])


def request(url: str, payload: dict[str, object] | None = None) -> dict[str, object]:
    data = None if payload is None else json.dumps(payload).encode("utf-8")
    method = "GET" if payload is None else "POST"
    with urllib.request.urlopen(
        urllib.request.Request(
            url,
            data=data,
            method=method,
            headers={"Content-Type": "application/json"},
        ),
        timeout=5,
    ) as response:
        return json.loads(response.read())


def command(base: str, revision: int, kind: str, **fields: object) -> dict[str, object]:
    body = request(
        base + "api/command",
        {"revision": revision, "type": kind, **fields},
    )
    assert body["ok"] is True
    return body


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="mcore-application-check-") as directory:
        project = Path(directory) / "first-pulse"
        shutil.copytree(ROOT / "examples/first-pulse", project)
        port = free_port()
        base = f"http://127.0.0.1:{port}/"
        process = subprocess.Popen(
            [
                "cargo",
                "run",
                "--quiet",
                "--locked",
                "-p",
                "mcore-cli",
                "--",
                "editor",
                str(project),
                "--no-open",
                "--port",
                str(port),
            ],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        try:
            for _ in range(100):
                try:
                    initial = request(base + "api/project")
                    break
                except OSError:
                    if process.poll() is not None:
                        output = process.stdout.read() if process.stdout else ""
                        raise SystemExit(f"[application-check] editor exited early:\n{output}")
                    time.sleep(0.05)
            else:
                raise SystemExit("[application-check] editor did not become ready")

            project_view = initial["project"]
            assert isinstance(project_view, dict)
            assert project_view["revision"] == 0
            assert len(project_view["tracks"]) == 2
            assert sum(len(track["notes"]) for track in project_view["tracks"]) == 35

            edited = command(
                base,
                0,
                "set_bus_gain",
                bus_id="bus:music",
                numerator=7,
                denominator=10,
            )
            assert edited["project"]["dirty"] is True

            materialized = command(
                base,
                1,
                "materialize_track",
                track_id="track:glass",
            )
            created = materialized["result"]["created_track_id"]
            assert created == "track:glass-materialized-01"
            assert len(materialized["project"]["tracks"]) == 3

            changed = command(
                base,
                2,
                "set_event_degree",
                event_id="event:glass-materialized-01.e00000",
                degree=5,
            )
            materialized_track = changed["project"]["tracks"][-1]
            assert materialized_track["notes"][0]["degree"] == 5
            assert materialized_track["notes"][0]["source_event_id"] == "event:glass.00000"

            deleted = command(
                base,
                3,
                "delete_event",
                event_id="event:glass-materialized-01.e00001",
            )
            assert len(deleted["project"]["tracks"][-1]["notes"]) == 27
            restored = command(base, 4, "undo")
            assert len(restored["project"]["tracks"][-1]["notes"]) == 28
            removed_again = command(base, 5, "redo")
            assert len(removed_again["project"]["tracks"][-1]["notes"]) == 27
            restored_again = command(base, 6, "undo")
            assert len(restored_again["project"]["tracks"][-1]["notes"]) == 28

            saved = command(base, 7, "save")
            assert saved["result"]["saved"] is True
            assert saved["project"]["dirty"] is False
            request(base + "api/shutdown", {})
            process.wait(timeout=10)
            assert process.returncode == 0
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)

        source = (project / "score/main.mcore").read_text(encoding="utf-8")
        assert "gain: 7 / 10" in source
        assert "materialized-from: track:glass" in source
        assert "event e00000 at" in source
        assert "note(5," in source

        checked = subprocess.run(
            [
                "cargo",
                "run",
                "--quiet",
                "--locked",
                "-p",
                "mcore-cli",
                "--",
                "check",
                str(project),
            ],
            cwd=ROOT,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            check=False,
        )
        if checked.returncode != 0:
            raise SystemExit("[application-check] saved project rejected:\n" + checked.stdout)
        assert "63 note event(s)" in checked.stdout

    print(
        "[application-check] OK: graphical API edit, safe sampler project, "
        "materialize/edit/delete, undo/redo, atomic save, and CLI reload"
    )


if __name__ == "__main__":
    main()
