#!/usr/bin/env python3
"""Native P6 engineering checks; no external audio dependencies or assets."""
import argparse
import array
import hashlib
import json
import math
import platform
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / 'examples/violin-lab'


def invoke(args, valid=True):
    proc = subprocess.run(['cargo', 'run', '--quiet', '--release', '-p', 'mcore-cli', '--', *map(str, args)], cwd=ROOT, capture_output=True, text=True)
    if valid:
        assert proc.returncode == 0, proc.stdout + proc.stderr
    else:
        assert proc.returncode != 0, 'unexpected success: ' + str(args)
    return proc.stdout + proc.stderr


def read_float(path):
    raw = path.read_bytes()
    assert raw[:4] == b'RIFF' and raw[8:12] == b'WAVE'
    offset = 12
    channels = None
    samples = None
    while offset + 8 <= len(raw):
        key = raw[offset:offset + 4]
        size = struct.unpack_from('<I', raw, offset + 4)[0]
        chunk = raw[offset + 8:offset + 8 + size]
        if key == b'fmt ':
            fmt, channels = struct.unpack_from('<HH', chunk)
            assert fmt == 3 and channels == 2
        if key == b'data':
            samples = array.array('f')
            samples.frombytes(chunk)
            if sys.byteorder != 'little': samples.byteswap()
        offset += 8 + size + size % 2
    assert samples is not None and channels == 2 and len(samples) % 2 == 0
    return samples


def render(project, destination, rate=48000, block=256, expected=None, valid=True):
    out = invoke(['render', project, '--sample-rate', rate, '--block-size', block, '--voices', 64, '--format', 'float32', '--tail-frames', rate // 2, '--output', destination, '--force'], valid)
    if not valid: return None
    match = re.search(r'overload (\d+) sample\(s\), clipped (\d+) sample\(s\), started (\d+) note\(s\), stolen (\d+) voice\(s\)', out)
    assert match, out
    overload, clipped, started, stolen = map(int, match.groups())
    assert not (overload or clipped or stolen), out
    if expected is not None: assert started == expected, out
    samples = read_float(destination)
    assert all(math.isfinite(x) and abs(x) <= 1.0 for x in samples)
    assert any(samples), out
    return {'sha256': hashlib.sha256(destination.read_bytes()).hexdigest(), 'peak': max(map(abs, samples)), 'rms': math.sqrt(sum(x*x for x in samples)/len(samples)), 'notes': started, 'rate': rate, 'block': block}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--out', type=Path, help='retain WAVs and report here (outside repo recommended)')
    ap.add_argument('--kreutzer', type=Path, help='optional original 130-note project; no substitute transcription')
    args = ap.parse_args()
    with tempfile.TemporaryDirectory() as td:
        temp = Path(td)
        output = args.out or temp / 'wav'
        output.mkdir(parents=True, exist_ok=True)
        reports = {}
        def run(name, project, rate=48000, block=256, expected=None):
            path = output / (name + '.wav')
            reports[name] = render(project, path, rate, block, expected)
            return reports[name]['sha256']
        # Identical score, preserved legacy preset, dry native A/B.
        events = lambda p: [line for line in (p/'score/main.mcore').read_text().splitlines() if line.strip().startswith('event ')]
        assert events(LAB/'p5-expressive') == events(LAB/'p6-body')
        assert len(events(LAB/'p6-body')) == 78
        p5 = run('p5', LAB/'p5-expressive', expected=78)
        p6 = run('p6', LAB/'p6-body', expected=78)
        assert p5 != p6
        for block in (64, 1024):
            assert run(f'p6-b{block}', LAB/'p6-body', block=block, expected=78) == p6
        for rate in (44100, 96000):
            run(f'p6-r{rate}', LAB/'p6-body', rate=rate, expected=78)
        strings = ROOT/'examples/acoustic-strings'
        roll = run('strings', strings, expected=6)
        assert run('strings-b64', strings, block=64, expected=6) == roll
        score = (strings/'score/main.mcore').read_text()
        scratch = temp/'case'; shutil.copytree(strings, scratch)
        entry = scratch/'score/main.mcore'
        for invalid in [score.replace('gate_delay_ms: 60', 'gate_delay_ms: 20'), score.replace('string_id: 2', 'string_id: 1'), score.replace('vibrato_depth: (0,0,350,0,700,25,1000,15)', 'vibrato_depth: (0,0,350,101,1000,15)'), score.replace('gate_trim_ms: 440', 'gate_trim_ms: 600')]:
            entry.write_text(invalid)
            render(scratch, temp/'invalid.wav', valid=False)
        # Fundamental verification in non-12-EDO (isolated partial, no vibrato).
        for edo in (11, 19):
            base = f'tuning t = edo({edo}, period: 2/1, reference: 220 Hz)\nclock main = tempo(120 bpm) * meter(4/4)\nbus master = master(gain: 1/2, pan: 0)\ninstrument s = builtin.synth(physical_voice: 1, acoustic_body: 1, body_dry: 100, body_coupling: 0, harmonics: 1, attack_ms: 1, release_ms: 1)\ntrack line(clock: main, tuning: t, instrument: s) -> master {{ play note(3, duration: 4, pitch_curve: (0,17,1000,17)) }}\n'
            entry.write_text(base)
            path = output/f'edo{edo}.wav'
            reports[f'edo{edo}'] = render(scratch, path, expected=1)
            left = read_float(path)[::2]
            crossings = [i for i in range(24001, 72000) if left[i-1] <= 0 < left[i]]
            measured = 48000 * (len(crossings)-1)/(crossings[-1]-crossings[0])
            target = 220 * 2**(3/edo + 17/1200)
            assert abs(1200*math.log2(measured/target)) < 2, (measured, target)
            reports[f'edo{edo}'].update(f0_hz=measured, target_hz=target)
        if args.kreutzer:
            run('kreutzer-original', args.kreutzer, expected=130)
        report = {'platform': platform.platform(), 'render': reports, 'kreutzer_supplied': bool(args.kreutzer), 'quality': 'not assessed; listening gate remains open'}
        (output/'report.json').write_text(json.dumps(report, indent=2)+'\n')
        print(json.dumps(report, indent=2))
    print('PASS: P6 native dry render, determinism, contact constraints, tuning')


if __name__ == '__main__': main()
