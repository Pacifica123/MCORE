#!/usr/bin/env python3
"""Native P5 regression; no external DSP or audio packages."""
import json
import re
import shutil
import tempfile
from pathlib import Path
from check_expressive_synthesis import ROOT, TRACK, render, rms


def main():
    lab = ROOT / "examples/violin-lab"
    score_events = []
    for variant in ("p4", "p5-neutral", "p5-expressive"):
        score = (lab / variant / "score/main.mcore").read_text()
        events = [re.sub(r", pressure_start: \d+, pressure_end: \d+", "", line)
                  for line in score.splitlines() if line.strip().startswith("event ")]
        score_events.append(events)
    assert score_events[0] == score_events[1] == score_events[2]
    assert len(score_events[0]) == json.loads((lab / "phrases.json").read_text())["note_count"]
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp)
        (project / "score").mkdir()
        shutil.copy(ROOT / "examples/chamber-nineteen/mcore.toml", project)
        plain = "harmonics: 1, attack_ms: 5, release_ms: 100"
        phys = plain + ", physical_voice: 1"
        old = render(project, plain, tail=12000)
        new = render(project, phys, tail=12000)
        assert old[48000:] == type(old)("h", [0] * 12000)
        assert rms(new[48000:49000]) > 500
        assert rms(new[51000:52000]) < rms(new[48000:49000])
        assert not any(new[53000:])
        assert new == render(project, phys, tail=12000, block=64)

        # A repeated pitch slurred across a boundary is equivalent to one held pitch.
        # In particular, vibrato does not restart; no RNG-dependent layers in this test.
        legato = phys + ", legato: 1, vibrato_cents: 23, vibrato_rate_mhz: 4700"
        split = TRACK.replace("note(0, duration: 2)", "seq(note(0, duration: 1), note(0, duration: 1))")
        assert render(project, legato, tail=12000) == render(project, legato, track=split, tail=12000)
        jump = split.replace("note(0, duration: 1))", "note(7, duration: 1))")
        linked = render(project, legato + ", glide_ms: 50", track=jump, tail=12000)
        assert rms(linked[23500:24500]) > 500
        assert abs(linked[24000] - linked[23999]) < 1800
        assert linked == render(project, legato + ", glide_ms: 50", track=jump, tail=12000, block=1024)

        # A resonator can be driven by the pitched source even with zero dry harmonic mix.
        body = "physical_voice: 1, harmonics: 1, harmonic_mix: 0, resonance_mix: 100, resonator1_hz: 220, resonator_decay_ms: 200, attack_ms: 2, release_ms: 0"
        resonant = render(project, body + ", body_drive: 100", tail=12000)
        noise_body = render(project, body + ", body_drive: 0", tail=12000)
        assert rms(resonant[20000:40000]) > 2 * rms(noise_body[20000:40000])
        assert rms(resonant[48000:49000]) > 100
        assert not any(resonant[58000:])
        assert resonant == render(project, body + ", body_drive: 100", tail=12000, block=64)

        # Pressure changes excitation without modifying note duration or velocity.
        swell = TRACK.replace("duration: 2)", "duration: 2, pressure_start: 10, pressure_end: 90)")
        ramp = render(project, phys, track=swell, tail=12000)
        assert len(ramp) == len(new)
        assert rms(ramp[36000:42000]) > 2 * rms(ramp[4000:10000])
        assert ramp == render(project, phys, track=swell, tail=12000, block=1024)
        repeated = TRACK.replace("note(0, duration: 2)", "note(0, duration: 1, pressure_start: 35, pressure_end: 75).repeat(2)")
        explicit = 'track line(clock: main, tuning: t, instrument: s) -> master { event a at 0 from "event:source" = note(0, duration: 1, pressure_start: 35, pressure_end: 75) event b at 1 from "event:source" = note(0, duration: 1, pressure_start: 35, pressure_end: 75) }'
        assert render(project, phys, track=repeated, tail=12000) == render(project, phys, track=explicit, tail=12000)
        stacc = TRACK.replace("duration: 2)", "duration: 2, articulation: staccato)")
        short = render(project, phys, track=stacc, tail=12000)
        assert rms(short[26410:26800]) > 100
        assert not any(short[29000:])
        # Defaults keep P4 unchanged; invalid ranges and wrong-mode gestures fail closed.
        assert old == render(project, plain + ", physical_voice: 0, control_ms: 12, body_drive: 70", tail=12000)
        for invalid in ("physical_voice: 2", "control_ms: 0", "control_ms: 201", "body_drive: 101"):
            render(project, invalid, valid=False)
        render(project, phys, track=swell.replace("90", "101"), valid=False)
        render(project, plain, track=swell, valid=False)
    print("PASS: physical voice lifetime, continuous LFO/phase, harmonic body drive, pressure and block invariance")


if __name__ == "__main__":
    main()
