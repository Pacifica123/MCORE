#!/usr/bin/env python3
"""Cheap repository checks that do not duplicate the Rust compiler."""

from __future__ import annotations

import hashlib
import tomllib
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent

REQUIRED_FILES = (
    "Cargo.toml",
    "Cargo.lock",
    "docs/physics/contract.md",
    "docs/physics/measurement-identification.md",
    "docs/physics/experiments/ph08-measurement-plan.md",
    "tools/physics/identification.py",
    "tools/physics/contact_identification.py",
    "tools/physics/check_identification.py",
    "docs/physics/bowed-string-dynamics.md",
    "docs/physics/experiments/ph06-observations.md",
    "crates/mcore-physics/src/bowed.rs",
    "crates/mcore-physics/src/bin/bow-lab.rs",
    "tools/physics/check_bow.py",
    "tools/physics/render_bow_lab.py",
    "docs/physics/plucked-strings.md",
    "crates/mcore-physics/src/plucked.rs",
    "tools/physics/check_guitar.py",
    "examples/physics-guitar/score/main.mcore",
    "examples/physics-guitar-demo/score/main.mcore",
    "docs/physics/instrument-runtime.md",
    "crates/mcore-engine/src/physics_runtime.rs",
    "tools/physics/check_runtime.py",
    "examples/physics-runtime/mcore.toml",
    "examples/physics-runtime/score/main.mcore",
    "crates/mcore-physics/Cargo.toml",
    "crates/mcore-physics/src/lib.rs",
    "crates/mcore-physics/src/bin/physics-lab.rs",
    "tools/physics/check_physics.py",
    "docs/physics/mechanical-dynamics.md",
    "crates/mcore-physics/src/mechanics.rs",
    "crates/mcore-physics/src/duffing.rs",
    "crates/mcore-physics/src/bin/mechanics-lab.rs",
    "tools/physics/check_mechanics.py",
    "docs/physics/distributed-vibrations.md",
    "crates/mcore-physics/src/string.rs",
    "crates/mcore-physics/src/bin/string-lab.rs",
    "tools/physics/check_strings.py",
    "docs/physics/physical-coupling.md",
    "crates/mcore-physics/src/coupling.rs",
    "crates/mcore-physics/src/radiation.rs",
    "crates/mcore-physics/src/bin/coupling-lab.rs",
    "tools/physics/check_coupling.py",
    "README.md",
    "docs/architecture.md",
    "docs/application-api-and-minimal-editor.md",
    "docs/hot-reload.md",
    "docs/language-v0.md",
    "docs/mixer-automation.md",
    "docs/offline-wav-render.md",
    "docs/plugin-hosting.md",
    "docs/product-contract.md",
    "docs/project-format-v0.md",
    "docs/realtime-audio-output.md",
    "docs/realtime-safety.md",
    "docs/roadmap.md",
    "docs/materialize-generated-music.md",
    "docs/nonlinear-arrangement-graph.md",
    "docs/bus-capture-and-live-loop.md",
    "docs/sampler-and-audio-assets.md",
    "docs/scheduler-and-synth.md",
    "docs/spatial-audio-and-ambisonics.md",
    "docs/editable-3d-music-view.md",
    "docs/roadmap-alpha-v0.md",
    "examples/first-pulse/mcore.toml",
    "examples/first-pulse/assets/glass-hit.wav",
    "examples/first-pulse/score/main.mcore",
    "examples/first-pulse/view3d.mcore",
    "examples/nonlinear-pulse/mcore.toml",
    "examples/nonlinear-pulse/score/main.mcore",
    "examples/nonlinear-pulse/README.md",
    "examples/plugin-fail-open/mcore.toml",
    "examples/plugin-fail-open/plugins.mcore",
    "examples/plugin-fail-open/score/main.mcore",
    "examples/spatial-orbit/mcore.toml",
    "examples/spatial-orbit/spatial.mcore",
    "examples/spatial-orbit/score/main.mcore",
    "crates/mcore-spatial/Cargo.toml",
    "crates/mcore-spatial/src/lib.rs",
    "crates/mcore-view3d/Cargo.toml",
    "crates/mcore-view3d/src/lib.rs",
    "crates/mcore-plugin/Cargo.toml",
    "crates/mcore-plugin/src/lib.rs",
    "crates/mcore-plugin-host/Cargo.toml",
    "crates/mcore-plugin-host/src/main.rs",
    "crates/mcore-reference-clap/Cargo.toml",
    "crates/mcore-reference-clap/src/lib.rs",
    "tools/check_application_workflow.py",
    "tools/check_offline_render.py",
    "tools/check_arrangement_capture.py",
    "tools/check_plugin_hosting.py",
    "tools/check_spatial_audio.py",
    "tools/check_editable_3d.py",
    "tools/generate_example_asset.py",
)


def fail(message: str) -> None:
    raise SystemExit(f"[contract-check] {message}")


def check_required_files() -> None:
    missing = [relative for relative in REQUIRED_FILES if not (ROOT / relative).is_file()]
    if missing:
        fail("missing required files: " + ", ".join(missing))


def check_text_files() -> None:
    for path in sorted(ROOT.rglob("*")):
        if not path.is_file() or "target" in path.parts:
            continue
        if path.suffix not in {".md", ".mcore", ".py", ".rs", ".toml", ".yml"}:
            continue
        raw = path.read_bytes()
        if b"\r\n" in raw:
            fail(f"{path.relative_to(ROOT)} uses CRLF instead of LF")
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as error:
            fail(f"{path.relative_to(ROOT)} is not UTF-8: {error}")
        for line_number, line in enumerate(text.splitlines(), start=1):
            if line.rstrip() != line:
                fail(f"{path.relative_to(ROOT)}:{line_number} has trailing whitespace")


def check_toml_files() -> None:
    for path in sorted(ROOT.rglob("*.toml")):
        if "target" in path.parts:
            continue
        try:
            tomllib.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
            fail(f"invalid TOML in {path.relative_to(ROOT)}: {error}")


def check_example_manifest() -> None:
    manifest = (ROOT / "examples/first-pulse/mcore.toml").read_text(encoding="utf-8")
    required_fragments = (
        'format = "mcore-project"',
        "format_version = 0",
        'entry = "score/main.mcore"',
        "deterministic_seed =",
    )
    missing = [fragment for fragment in required_fragments if fragment not in manifest]
    if missing:
        fail("example manifest lacks: " + ", ".join(missing))


def check_workspace_members() -> None:
    workspace = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    for member in (
        "crates/mcore-physics",
        "crates/mcore-application",
        "crates/mcore-assets",
        "crates/mcore-audio",
        "crates/mcore-capture",
        "crates/mcore-domain",
        "crates/mcore-editor",
        "crates/mcore-engine",
        "crates/mcore-language",
        "crates/mcore-live",
        "crates/mcore-mixer",
        "crates/mcore-plugin",
        "crates/mcore-plugin-host",
        "crates/mcore-reference-clap",
        "crates/mcore-project",
        "crates/mcore-render",
        "crates/mcore-scheduler",
        "crates/mcore-spatial",
        "crates/mcore-view3d",
        "crates/mcore-cli",
    ):
        if f'"{member}"' not in workspace:
            fail(f"workspace does not include {member}")


def check_realtime_output_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "mcore play",
        "--backend pipewire",
        "--features jack-backend",
        "mcore live",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks realtime output contract: " + ", ".join(missing))

    audio_manifest = (ROOT / "crates/mcore-audio/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if 'jack-backend = ["dep:jack"]' not in audio_manifest:
        fail("JACK must remain an explicit optional feature")


def check_hot_reload_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "mcore live",
        "--apply block",
        "--apply cycle:five",
        "mcore-mixer",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks hot-reload contract: " + ", ".join(missing))

    audio_manifest = (ROOT / "crates/mcore-audio/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if 'rtrb = "=0.3.4"' not in audio_manifest:
        fail("realtime snapshot exchange must use the fixed rtrb dependency")

    hot_reload = (ROOT / "docs/hot-reload.md").read_text(encoding="utf-8")
    required_fragments = (
        "SPSC",
        "retired",
        "Last-good",
        "boundary_fallbacks",
    )
    missing = [fragment for fragment in required_fragments if fragment not in hot_reload]
    if missing:
        fail("hot-reload document lacks: " + ", ".join(missing))


def check_mixer_automation_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "master, channel, group и aux",
        "feedback-посылы",
        "automation lanes",
        "MVP-roadmap завершён целиком",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks mixer/automation contract: " + ", ".join(missing))

    contract = (ROOT / "docs/mixer-automation.md").read_text(encoding="utf-8")
    required_fragments = (
        "base + sum(lane_value * lane_depth)",
        "feedback_clamps",
        "Числовые параметры",
        "Loop и hot reload",
        "262144",
    )
    missing = [fragment for fragment in required_fragments if fragment not in contract]
    if missing:
        fail("mixer/automation document lacks: " + ", ".join(missing))

    engine_manifest = (ROOT / "crates/mcore-engine/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if "mcore-mixer" not in engine_manifest:
        fail("engine must execute the dedicated mcore-mixer runtime")


def check_offline_render_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "mcore render",
        "--format pcm16",
        "--tail-frames 48000",
        "ровно `302000` frames",
        "`--force`",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks offline render contract: " + ", ".join(missing))

    contract = (ROOT / "docs/offline-wav-render.md").read_text(encoding="utf-8")
    required_fragments = (
        "float32",
        "pcm16",
        "classic RIFF/WAV",
        "2416056 bytes",
        "overload",
        "clipped",
        "побайтно совпадают",
    )
    missing = [fragment for fragment in required_fragments if fragment not in contract]
    if missing:
        fail("offline render document lacks: " + ", ".join(missing))

    render_manifest = (ROOT / "crates/mcore-render/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if "mcore-engine" not in render_manifest or "mcore-scheduler" not in render_manifest:
        fail("offline render must reuse the engine and scheduler")

    roadmap = (ROOT / "docs/roadmap.md").read_text(encoding="utf-8")
    missing_u = [
        item
        for item in ("U02", "U08", "U10", "U11", "U12", "U13", "U14", "U15", "U16")
        if item not in roadmap
    ]
    if missing_u:
        fail("roadmap omits remaining U items: " + ", ".join(missing_u))


def check_executable_language_example() -> None:
    score = (ROOT / "examples/first-pulse/score/main.mcore").read_text(
        encoding="utf-8"
    )
    required_fragments = (
        'audio glass_hit = wav("assets/glass-hit.wav")',
        "tuning nineteen = edo(19",
        "clock five = main.rate(5/7).phase(1/3)",
        "instrument pulse = builtin.sine()",
        "instrument glass_sampler = builtin.sampler(asset: glass_hit)",
        "bus music = group(output: master",
        "send shimmer-return = shimmer -> music",
        "automation breathe(target: music.gain",
        "automation flicker(target: music.gain",
        "-> glass {",
        "track sampled-glass(",
        "play cell.repeat(7).stretch(5/4)",
    )
    missing = [fragment for fragment in required_fragments if fragment not in score]
    if missing:
        fail("language example lacks: " + ", ".join(missing))


def check_editor_sampler_materialization_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "mcore editor",
        "Pattern Editor",
        'audio glass_hit = wav("assets/glass-hit.wav")',
        "естественной скорости",
        "Materialize",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks U10/U08/U14 contract: " + ", ".join(missing))

    roadmap = (ROOT / "docs/roadmap.md").read_text(encoding="utf-8")
    for stage in (
        "application-api-and-minimal-editor",
        "sampler-and-audio-assets",
        "materialize-generated-music",
    ):
        if stage not in roadmap:
            fail(f"roadmap omits completed stage {stage}")

    cli_manifest = (ROOT / "crates/mcore-cli/Cargo.toml").read_text(encoding="utf-8")
    for dependency in ("mcore-application", "mcore-assets", "mcore-editor"):
        if dependency not in cli_manifest:
            fail(f"CLI does not expose {dependency}")

    engine_manifest = (ROOT / "crates/mcore-engine/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if "mcore-assets" in engine_manifest:
        fail("audio decoding must remain outside the realtime engine")

    asset = ROOT / "examples/first-pulse/assets/glass-hit.wav"
    digest = hashlib.sha256(asset.read_bytes()).hexdigest()
    expected = "f4a9f246e88324dc9f22a12e963b645bbc6ffd1070f46e25c6f2999ad4b2c105"
    if digest != expected:
        fail(f"normative sampler asset changed: {digest}")


def check_arrangement_capture_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_fragments = (
        "mcore capture-loop",
        "examples/nonlinear-pulse --route full",
        "post-fader",
        "PreparedAudioAsset",
        "plugin-hosting",
    )
    missing = [fragment for fragment in required_fragments if fragment not in readme]
    if missing:
        fail("README lacks U11/U15 contract: " + ", ".join(missing))

    score = (ROOT / "examples/nonlinear-pulse/score/main.mcore").read_text(
        encoding="utf-8"
    )
    required_score = (
        "arrangement form(clock: main, start: intro, default: full)",
        "transition intro -> drive when full",
        "transition intro -> sparse when sparse",
        "transition drive -> drive repeat 1",
    )
    missing = [fragment for fragment in required_score if fragment not in score]
    if missing:
        fail("nonlinear example lacks: " + ", ".join(missing))

    roadmap = (ROOT / "docs/roadmap.md").read_text(encoding="utf-8")
    for stage in ("nonlinear-arrangement-graph", "bus-capture-and-live-loop"):
        if stage not in roadmap:
            fail(f"roadmap omits completed stage {stage}")
    if roadmap.count("Статус: завершён.") < 12:
        fail("roadmap does not mark all twelve completed stages")

    engine_manifest = (ROOT / "crates/mcore-engine/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if "mcore-capture" not in engine_manifest or "mcore-assets" in engine_manifest:
        fail("engine must use capture without depending on the WAV decoder")
    capture_manifest = (ROOT / "crates/mcore-capture/Cargo.toml").read_text(
        encoding="utf-8"
    )
    for dependency in ("mcore-assets", "mcore-domain"):
        if dependency not in capture_manifest:
            fail(f"capture adapter lacks {dependency}")


def check_plugin_hosting_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_readme = (
        "plugins.mcore",
        "mcore-plugin-host",
        "block-delayed dry bypass",
        "plugin processed/bypassed/failed",
        "examples/plugin-fail-open",
    )
    missing = [fragment for fragment in required_readme if fragment not in readme]
    if missing:
        fail("README lacks U12 contract: " + ", ".join(missing))

    contract = (ROOT / "docs/plugin-hosting.md").read_text(encoding="utf-8")
    required_contract = (
        "PreparedPluginGraph",
        "bounded SPSC",
        "mcore-plugin-host",
        "plugin_processed_nodes",
        "precision=midi1",
        "перезапуска",
    )
    missing = [fragment for fragment in required_contract if fragment not in contract]
    if missing:
        fail("plugin-hosting document lacks: " + ", ".join(missing))

    plugin_source = (ROOT / "crates/mcore-plugin/src/lib.rs").read_text(encoding="utf-8")
    for fragment in (
        "#![forbid(unsafe_code)]",
        "PreparedPluginGraph",
        "RingBuffer::new",
        "MCORE_PLUGIN_HOST",
        "impl Drop for HostProcess",
    ):
        if fragment not in plugin_source:
            fail(f"safe plugin bridge lacks {fragment}")

    host_source = (ROOT / "crates/mcore-plugin-host/src/main.rs").read_text(
        encoding="utf-8"
    )
    for fragment in (
        "#![allow(unsafe_code)]",
        "Symbol<'_, *const ClapPluginEntry>",
        "Library::new",
        "CLAP_PROCESS_SLEEP",
    ):
        if fragment not in host_source:
            fail(f"isolated CLAP host lacks {fragment}")

    scheduler_manifest = (ROOT / "crates/mcore-scheduler/Cargo.toml").read_text(
        encoding="utf-8"
    )
    engine_manifest = (ROOT / "crates/mcore-engine/Cargo.toml").read_text(
        encoding="utf-8"
    )
    host_manifest = (ROOT / "crates/mcore-plugin-host/Cargo.toml").read_text(
        encoding="utf-8"
    )
    if "mcore-plugin" not in scheduler_manifest or "mcore-plugin" not in engine_manifest:
        fail("scheduler and engine must share the prepared plugin graph")
    if "libloading" not in host_manifest or "libloading" in engine_manifest:
        fail("native plugin ABI must remain isolated in mcore-plugin-host")

    example = (ROOT / "examples/plugin-fail-open/plugins.mcore").read_text(
        encoding="utf-8"
    )
    for fragment in ("plugin absent clap", "plugin legacy lv2", "precision=midi1"):
        if fragment not in example:
            fail(f"fail-open example lacks {fragment}")

    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    if "python3 tools/check_plugin_hosting.py" not in workflow:
        fail("CI does not execute the plugin-hosting integration check")


def check_spatial_audio_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    required_readme = (
        "spatial.mcore",
        "ambisonic-foa",
        "surround-5.1",
        "examples/spatial-orbit",
        "tools/check_spatial_audio.py",
    "tools/check_editable_3d.py",
    )
    missing = [fragment for fragment in required_readme if fragment not in readme]
    if missing:
        fail("README lacks U16 contract: " + ", ".join(missing))

    contract = (ROOT / "docs/spatial-audio-and-ambisonics.md").read_text(
        encoding="utf-8"
    )
    required_contract = (
        "PreparedSpatialScene",
        "AmbiX",
        "W, Y, Z, X",
        "post-fader",
        "allocation-stable",
        "restart",
    )
    missing = [fragment for fragment in required_contract if fragment not in contract]
    if missing:
        fail("spatial-audio document lacks: " + ", ".join(missing))

    spatial_source = (ROOT / "crates/mcore-spatial/src/lib.rs").read_text(
        encoding="utf-8"
    )
    for fragment in (
        "#![forbid(unsafe_code)]",
        "PreparedSpatialScene",
        "AmbisonicCoefficients",
        "AmbisonicFirstOrder",
        "Surround51",
        "FRAC_1_SQRT_2",
    ):
        if fragment not in spatial_source:
            fail(f"spatial runtime lacks {fragment}")

    scheduler_manifest = (ROOT / "crates/mcore-scheduler/Cargo.toml").read_text(
        encoding="utf-8"
    )
    engine_manifest = (ROOT / "crates/mcore-engine/Cargo.toml").read_text(
        encoding="utf-8"
    )
    for manifest, name in (
        (scheduler_manifest, "scheduler"),
        (engine_manifest, "engine"),
    ):
        if "mcore-spatial" not in manifest:
            fail(f"{name} does not use the prepared spatial scene")

    engine_source = (ROOT / "crates/mcore-engine/src/sine.rs").read_text(
        encoding="utf-8"
    )
    for fragment in (
        "spatial_source_blocks",
        "process_interleaved",
        "decode_frame",
        "SpatialSceneMismatch",
    ):
        if fragment not in engine_source:
            fail(f"engine spatial path lacks {fragment}")

    example = (ROOT / "examples/spatial-orbit/spatial.mcore").read_text(
        encoding="utf-8"
    )
    for fragment in ("decoder ambisonic-foa", "source low", "source high"):
        if fragment not in example:
            fail(f"spatial example lacks {fragment}")

    roadmap = (ROOT / "docs/roadmap.md").read_text(encoding="utf-8")
    if "`spatial-audio-and-ambisonics` — U16" not in roadmap:
        fail("roadmap omits U16 stage")
    if "| U16 | Пространственная сцена и Ambisonics | нет | завершено этапом 14 |" not in roadmap:
        fail("roadmap does not mark U16 completed")

    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    if "python3 tools/check_spatial_audio.py" not in workflow:
        fail("CI does not execute the spatial-audio integration check")


def check_editable_3d_contract() -> None:
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    for fragment in (
        "0.1.0-mvp",
        "view3d.mcore",
        "docs/roadmap-alpha-v0.md",
        "tools/check_editable_3d.py",
    ):
        if fragment not in readme:
            fail(f"README lacks U13/MVP contract: {fragment}")

    contract = (ROOT / "docs/editable-3d-music-view.md").read_text(encoding="utf-8")
    for fragment in (
        "ApplicationSnapshot",
        "x = time",
        "materialized",
        "position",
        "direct",
    ):
        if fragment not in contract:
            fail(f"editable-3d document lacks {fragment}")

    roadmap = (ROOT / "docs/roadmap.md").read_text(encoding="utf-8")
    if "`editable-3d-music-view` — U13" not in roadmap or "Статус: завершён." not in roadmap:
        fail("MVP roadmap does not close U13")
    if "| U13 | Редактируемая 3D-визуализация | нет | завершено этапом 15 |" not in roadmap:
        fail("U13 table row is not completed")

    alpha = (ROOT / "docs/roadmap-alpha-v0.md").read_text(encoding="utf-8")
    for fragment in (
        "A: 1011101111",
        "B: 1111111111",
        "J: 10101111111?",
        "0.2.0-alpha.0",
        "G01`–`G08",
        "J03",
        "J02",
    ):
        if fragment not in alpha:
            fail(f"Alpha v0 roadmap lacks source-mask contract: {fragment}")

    workspace = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    if 'version = "0.1.0-mvp"' not in workspace:
        fail("workspace version is not the MVP release marker")

    editor_manifest = (ROOT / "crates/mcore-editor/Cargo.toml").read_text(encoding="utf-8")
    if "mcore-view3d" not in editor_manifest:
        fail("editor does not depend on mcore-view3d")

    application = (ROOT / "crates/mcore-application/src/lib.rs").read_text(encoding="utf-8")
    for fragment in (
        "SetEventPosition",
        "SetEventDuration",
        "SetEventVelocity",
        "SetEventPan",
    ):
        if fragment not in application:
            fail(f"application API lacks 3D edit command {fragment}")

    browser = (ROOT / "crates/mcore-editor/web/app.js").read_text(encoding="utf-8")
    for fragment in (
        "render3d",
        "setViewMapping",
        "begin3dDrag",
        "finish3dDrag",
        "exactRational",
        "set_event_position",
    ):
        if fragment not in browser:
            fail(f"browser 3D view lacks {fragment}")

    workflow = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
    if "python3 tools/check_editable_3d.py" not in workflow:
        fail("CI does not execute the editable-3d integration check")


def main() -> None:
    check_required_files()
    check_text_files()
    check_toml_files()
    check_example_manifest()
    check_workspace_members()
    check_executable_language_example()
    check_editor_sampler_materialization_contract()
    check_arrangement_capture_contract()
    check_plugin_hosting_contract()
    check_spatial_audio_contract()
    check_editable_3d_contract()
    check_realtime_output_contract()
    check_hot_reload_contract()
    check_mixer_automation_contract()
    check_offline_render_contract()
    print("[contract-check] OK")


if __name__ == "__main__":
    main()
