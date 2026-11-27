"""Native DSP/DSL regressions; run from any directory with cargo available."""
import array
import math
import shutil
import subprocess
import tempfile
from pathlib import Path
import wave

ROOT = Path(__file__).resolve().parents[1]
BASE = """tuning t = edo(12, period: 2/1, reference: 220 Hz)
clock main = tempo(120 bpm) * meter(4/4)
bus master = master(gain: 1/2, pan: 0)
"""
TRACK = "track line(clock: main, tuning: t, instrument: s) -> master { play note(0, duration: 2) }"


def render(project, params, track=TRACK, block=256, valid=True, base=BASE, tail=0):
    score = base + "instrument s = builtin.synth(" + params + ")\n" + track
    (project / "score/main.mcore").write_text(score, encoding="utf8")
    path = project / "result.wav"
    proc = subprocess.run(["cargo", "run", "--quiet", "-p", "mcore-cli", "--", "render", str(project),
                           "--sample-rate", "48000", "--format", "pcm16", "--block-size", str(block),
                           "--tail-frames", str(tail), "--output", str(path), "--force"],
                          cwd=ROOT, capture_output=True, text=True)
    if not valid:
        assert proc.returncode != 0, "invalid score accepted: " + score
        return
    assert proc.returncode == 0, proc.stderr
    with wave.open(str(path)) as wav:
        assert wav.getnchannels() == 2 and wav.getsampwidth() == 2
        data = array.array("h")
        data.frombytes(wav.readframes(wav.getnframes()))
    import sys
    if sys.byteorder != "little":
        data.byteswap()
    return data[::2]


def rms(data):
    return math.sqrt(sum(x*x for x in data) / len(data))


def crossings(data):
    return sum(a <= 0 < b for a, b in zip(data, data[1:]))


def p0(project):
    plain = "harmonics: 1, attack_ms: 0, release_ms: 0"
    legacy = render(project, plain)
    assert legacy == render(project, plain + ", brightness_end: 60, pitch_start_cents: 0, excitation_end: 100")
    bend = plain + ", pitch_start_cents: -600, pitch_end_cents: 600, excitation_start: 20, excitation_end: 100"
    bent = render(project, bend)
    assert bent == render(project, bend, block=64)
    assert crossings(bent[1000:9000]) < crossings(bent[-9000:-1000])
    assert rms(bent[1000:9000]) < rms(bent[-9000:-1000]) * 0.6
    bright = "harmonics: 16, brightness: 5, body_hz: 800"
    assert render(project, bright) != render(project, bright + ", brightness_end: 95, body_end: 10, vibrato_start_cents: 0, vibrato_cents: 45")
    render(project, "pitch_end_cents: -1201", valid=False)
    render(project, "vibrato_rate_mhz: 0", valid=False)


def p1(project):
    noise = "harmonic_mix: 0, noise_mix: 100, noise_color: 50, attack_ms: 1"
    data = render(project, noise)
    assert rms(data) > 100
    assert data == render(project, noise, block=1024)
    assert data != render(project, noise.replace("50", "100"))
    transient = render(project, "harmonic_mix: 0, transient_mix: 100, transient_ms: 20")
    assert rms(transient[100:1000]) > 10 * rms(transient[8000:16000])
    resonant = "harmonic_mix: 0, resonance_mix: 100, resonator1_hz: 800, resonator2_hz: 1700, resonator_decay_ms: 20"
    filtered = render(project, resonant)
    assert rms(filtered) > 5 and filtered != data
    assert filtered == render(project, resonant, block=64)
    render(project, "resonance_mix: 50", valid=False)
    render(project, "noise_mix: 101", valid=False)


def p2(project):
    phrase = TRACK.replace("note(0, duration: 2)", "seq(note(0, duration: 1), note(7, duration: 1))")
    params = "harmonics: 1, attack_ms: 30, release_ms: 40"
    disconnected = render(project, params, track=phrase)
    connected = render(project, params + ", legato: 1, glide_ms: 120", track=phrase)
    assert rms(connected[23500:24500]) > 4 * rms(disconnected[23500:24500])
    assert connected == render(project, params + ", legato: 1, glide_ms: 120", track=phrase, block=64)
    assert crossings(connected[24000:26000]) < crossings(connected[30000:32000])
    assert abs(connected[24000] - connected[23999]) < 1800
    render(project, "legato: 2", valid=False)
    render(project, "glide_ms: 2001", valid=False)


def p3(project):
    pulse = TRACK.replace("duration: 2", "duration: 1/4")
    params = "harmonics: 1, attack_ms: 1, release_ms: 2"
    dry = render(project, params, track=pulse, tail=96000)
    room = BASE.replace("pan: 0)", "pan: 0, reverb_mix: 65, reverb_decay_ms: 1100, reverb_damping: 55, reverb_diffusion: 80)")
    wet = render(project, params, track=pulse, base=room, tail=96000)
    assert rms(dry[9000:20000]) == 0
    assert rms(wet[9000:20000]) > 5
    assert rms(wet[60000:90000]) < rms(wet[9000:20000]) * 0.3
    assert wet == render(project, params, track=pulse, base=room, tail=96000, block=64)
    render(project, params, base=room.replace("1100", "0"), valid=False)
    render(project, params, base=room.replace("65", "101"), valid=False)


def p4(project):
    params = "harmonics: 12, attack_ms: 10, release_ms: 25"
    track = TRACK.replace("duration: 2)", "duration: 2, articulation: staccato)")
    staccato = render(project, params, track=track)
    assert rms(staccato[1000:12000]) > 100 and rms(staccato[30000:40000]) == 0
    normal = render(project, params)
    assert rms(normal[30000:40000]) > 100
    phrase = TRACK.replace("note(0, duration: 2)", "seq(note(0, duration: 1, articulation: tenuto), note(7, duration: 1, articulation: legato))")
    assert rms(render(project, params, track=phrase)[23500:24500]) > 100
    human = params + ", human_attack_pct: 45, human_velocity_pct: 25, human_pitch_cents: 15, phase_spread: 70, human_seed: 42"
    a = render(project, human)
    assert a == render(project, human, block=64)
    assert a != normal and a != render(project, human.replace("42", "43"))
    render(project, params, track=TRACK.replace("duration: 2)", "duration: 2, articulation: missing)"), valid=False)
    render(project, "human_pitch_cents: 101", valid=False)
    repeated = TRACK.replace("note(0, duration: 2)", "note(0, duration: 1, articulation: staccato).repeat(2)")
    data = render(project, params, track=repeated)
    assert rms(data[15000:23000]) == 0 and rms(data[39000:47000]) == 0
    explicit = 'track line(clock: main, tuning: t, instrument: s) -> master { event e at 0 from "event:source" = note(0, duration: 2, articulation: staccato) }'
    assert staccato == render(project, params, track=explicit)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp)
        (project / "score").mkdir()
        shutil.copy(ROOT / "examples/chamber-nineteen/mcore.toml", project)
        p0(project)
        p1(project)
        p2(project)
        p3(project)
        p4(project)
    print("PASS: expressive synthesis regressions")


if __name__ == "__main__":
    main()
