"""End-to-end acoustic regression. Run from the repository root with Python 3."""
import array
import math
import shutil
import struct
import subprocess
import tempfile
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / "examples/chamber-nineteen"
CLI = ROOT / "target/debug/mcore"
BASE = """tuning t = edo(19, period: 2/1, reference: 220 Hz)
clock main = tempo(120 bpm) * meter(4/4)
audio tone = wav("tone.wav")
bus master = master(gain: 1, pan: 0)
bus dry = group(output: master, gain: 1/2, pan: 0)
bus wet = aux(output: master, gain: 1/2, pan: 0)
"""


def write_tone(path, impulse=False):
    with wave.open(str(path), "wb") as output:
        output.setparams((1, 2, 48000, 0, "NONE", ""))
        values = (int(12000 * math.sin(i * math.tau * 220 / 48000))
                  if not impulse else 12000 * (i == 0) for i in range(48000))
        output.writeframes(b"".join(struct.pack("<h", x) for x in values))


def render(project, score, block=256, valid=True):
    (project / "score/main.mcore").write_text(score, encoding="utf8")
    out = project / "result.wav"
    result = subprocess.run([str(CLI), "render", str(project), "--format", "pcm16",
                             "--block-size", str(block), "--output", str(out), "--force"],
                            capture_output=True, text=True)
    if not valid:
        assert result.returncode, "invalid score was accepted"
        return
    assert result.returncode == 0, result.stderr
    with wave.open(str(out)) as wav:
        data = array.array("h")
        data.frombytes(wav.readframes(wav.getnframes()))
        import sys
        if sys.byteorder != "little":
            data.byteswap()
        return data[::2]


def main():
    subprocess.run(["cargo", "build", "-p", "mcore-cli"], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory() as tmp:
        project = Path(tmp)
        (project / "score").mkdir()
        shutil.copy(EXAMPLE / "mcore.toml", project)
        write_tone(project / "tone.wav")
        track = "track line(clock: main, tuning: t, instrument: s) -> dry { play note(6, duration: 1) }"
        sampler = "instrument s = builtin.sampler(asset: tone)"
        tuned = sampler.replace("tone)", "tone, root_hz: 220)")
        for instrument, expected in [(sampler, 220), (tuned, 220 * 2 ** (6 / 19))]:
            samples = render(project, BASE + instrument + "\n" + track)
            crossings = sum(a <= 0 < b for a, b in zip(samples, samples[1:]))
            assert abs(crossings * 2 - expected) <= 2, (crossings, expected)

        write_tone(project / "tone.wav", impulse=True)
        echo = "send e = dry -> wet(gain: 1/2, delay: 3/4 beats on main)\n"
        score = BASE + echo + sampler + "\n" + track
        for block in (64, 256, 1024):
            samples = render(project, score, block)
            assert [i for i, x in enumerate(samples) if x] == [0, 18000]
        render(project, score.replace("on main", "on missing"), valid=False)
        render(project, score.replace(sampler, "instrument s = builtin.synth(harmonics: 33)"), valid=False)
        demo = render(project, (EXAMPLE / "score/main.mcore").read_text())
        peaks = [max(abs(x) for x in demo[i:i+240000]) for i in range(0, 960000, 240000)]
        assert all(500 < p < 32767 for p in peaks), peaks
    print("PASS: sampler pitch, legacy one-shot, beat echo, diagnostics and quartet render")


if __name__ == "__main__":
    main()
