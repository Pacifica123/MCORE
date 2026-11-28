#!/usr/bin/env python3
"""PH9-B1: blind ablations on the same donor, then a phrase; no target audio read."""
import argparse
import csv
import json
import math
import random
import secrets
import tempfile
from pathlib import Path
import spectral_trajectory as st
import transfer_performance as tp
from identification import digest

SCHEMA = 'ph9b1-v1'
HARMONICS = 26
PITCH_CENTS = 37
TIME_RATIO = .7
WINDOW = 480
MIN_ACTIVE = 2 * st.RATE
MIN_CLIP = 4 * st.RATE
GAP = st.RATE // 4
LABELS = {
    'N0': 'donor waveform, no transformation',
    'N1': 'direct reconstruction, no transformation',
    'N2': 'PH9-A identity transfer, same pitch and duration',
    'N3': 'pitch only (+37 cents)',
    'N4': 'duration only (70 percent)',
    'N5': 'pitch and duration',
    'N6': 'duration only, unwarped central pitch clock',
    'P0': 'phrase: PH9-A sample playback',
    'P1': 'phrase: PH9-A spectral transfer',
}
FIELDS = ['clip', *tp.FIELDS[1:]]


def note_score(frames, hz):
    return {'sample_rate': st.RATE, 'frames': frames,
            'notes': [{'start': 0, 'end': frames, 'hz': hz}]}


def active_stats(x):
    # Operational audibility proxy, relative to each signal's loudest 10-ms RMS.
    # It is not a perceptual threshold or a measure of actual audible seconds.
    blocks = [(len(x[i:i+WINDOW]), tp.rms(x[i:i+WINDOW]))
              for i in range(0, len(x), WINDOW)]
    peak = max(v for _, v in blocks)
    st.need(peak > 1e-8, 'silent material')
    active = [(n,v) for n,v in blocks if v >= peak*.01]
    count = sum(n for n,_ in active)
    return count, math.sqrt(math.fsum(n*v*v for n,v in active)/count)


def active_frames(x):
    return active_stats(x)[0]


def active_rms(x):
    return active_stats(x)[1]


def loop_group(signals):
    faded = {k:tp.fade(x) for k,x in signals.items()}
    slot = math.ceil((max(len(x) for x in signals.values()) + GAP)/WINDOW)*WINDOW
    active = {k:active_frames(x+[0.]*(slot-len(x))) for k,x in faded.items()}
    repeats = max(2, math.ceil((MIN_ACTIVE+WINDOW)/min(active.values())), math.ceil(MIN_CLIP/slot))
    st.need(repeats*slot <= 60*st.RATE, 'too little active material; choose a longer donor/phrase')
    out = {k: (x + [0.]*(slot-len(x)))*repeats for k, x in faded.items()}
    st.need(all(active_frames(x) >= MIN_ACTIVE for x in out.values()), 'not enough active material after edge fades')
    return out, {'repetitions': repeats, 'slot_frames': slot, 'gap_frames': GAP,
                 'active_proxy_frames_per_copy': active,
                 'active_proxy_frames': {k: active_frames(x) for k,x in out.items()}}


def clock_control(warped, original, nominal_hz):
    # Identical amplitude trajectory and total duration. Only f0 differs.
    # Center crop keeps donor time at 1:1 rather than scaling it; not a
    # decomposition of vibrato from intonation, nor a promise of pitch fidelity.
    result = {**warped, 'knots': [r[:] for r in warped['knots']]}
    shift = (original['frames']-warped['frames'])/2
    st.need(shift >= 0, 'clock control requires compression')
    for r in result['knots']:
        r[1] = st.sample_rows(original['knots'], r[0]+shift)[0]
    result['transfer'] = {'algorithm': 'centered 1:1 donor f0 clock; warped amplitudes', 'nominal_hz': nominal_hz}
    return st.validate(result)


def build(manifest, donor_id=None, note_index=None):
    m, target, donors = tp.load_inputs(manifest)
    bank, provenance = tp.donor_bank(donors, HARMONICS)
    eligible = [d for d in bank if .4*st.RATE <= len(d['audio']) <= 2.5*st.RATE
                and (donor_id is None or d['id']==donor_id)
                and (note_index is None or d['note_index']==note_index)]
    st.need(eligible, 'choose a donor note with duration 0.4..2.5 s')
    d = min(eligible, key=lambda v: (-len(v['audio']), abs(math.log2(v['note']['hz']/440)), v['id'], v['note_index']))
    x = d['audio']; hz = d['note']['hz']; n = len(x); short = round(n*TIME_RATIO)
    score = note_score(n, hz)
    original = st.analyze(x, score, HARMONICS)
    isolated = {**d, 'note': score['notes'][0], 'rows': original['knots']}
    traj = {'N1': original}
    for k, length, f in [('N2',n,hz),('N3',n,hz*2**(PITCH_CENTS/1200)),
                         ('N4',short,hz),('N5',short,hz*2**(PITCH_CENTS/1200))]:
        traj[k], _ = tp.transfer(note_score(length,f), [isolated], HARMONICS)
    traj['N6'] = clock_control(traj['N4'], original, hz)
    phrase = target['score_data']
    traj['P1'], selected = tp.transfer(phrase, bank, HARMONICS)
    sources = {'N0': x, 'P0': tp.sampler(phrase, selected)}
    # target score is used only for the phrase; target audio is never decoded.
    info = {'evidence': m['evidence'], 'manifest_sha256': digest(manifest),
            'target_score_sha256': digest(target['score_path']), 'donors': provenance,
            'selected_note': {'id': d['id'], 'index': d['note_index'], 'hz': hz, 'frames': n},
            'phrase_mapping': traj['P1']['transfer']['mapping'],
            'harmonics': HARMONICS, 'pitch_cents': PITCH_CENTS, 'duration_ratio': TIME_RATIO}
    return sources, traj, info


def prepare(manifest, out, donor_id=None, note_index=None, reference_only=False, seed=None):
    st.need(not out.exists(), 'output must not exist')
    sources, traj, info = build(manifest, donor_id, note_index)
    out.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.ph9b1-', dir=out.parent) as tmp:
        stage = Path(tmp)/'result'; private = stage/'private'; blind = stage/'blind'
        private.mkdir(parents=True); blind.mkdir()
        for k,t in traj.items():
            st.write_json(private/(k+'.json'), t)
            st.render(t, private/(k+'.wav'), native=not reference_only)
            sources[k] = tp.raw_read(private/(k+'.wav'), t['frames'])
        for k in ('N0','P0'):
            st.write_wav(private/(k+'.wav'), sources[k])
            sources[k] = tp.raw_read(private/(k+'.wav'),len(sources[k]))
        key = {}; details = {}; groups = {}; rng = random.Random(seed if seed is not None else secrets.randbits(128))
        for group, prefix in [('note','N'),('phrase','P')]:
            signals = {k:x for k,x in sources.items() if k.startswith(prefix)}
            loops, plan = loop_group(signals)
            level = min(.1, *(.90*active_rms(x)/max(map(abs,x)) for x in loops.values()))
            order = sorted(loops); rng.shuffle(order)
            groups[group] = {**plan, 'active_rms_target':level, 'frames':len(next(iter(loops.values())))}
            for i,k in enumerate(order,1):
                name = f'{group}-{i:02d}.wav'; x = loops[k]; gain = level/active_rms(x)
                st.write_wav(blind/name,[v*gain for v in x]); key[name]=k
                details[name] = {'group':group,'gain':gain,'file_sha256':digest(blind/name),
                    'raw_sha256':digest(private/(k+'.wav')),'raw':tp.metrics(sources[k]),
                    'listening':tp.metrics(st.load_audio(blind/name)),
                    'listening_active_rms':active_rms(st.load_audio(blind/name))}
        st.write_json(private/'key.json', key)
        report = {'schema':SCHEMA, **info, 'renderer':'python_reference' if reference_only else 'native_rust',
                  'status':'SYNTHETIC_ONLY' if info['evidence']=='synthetic' else 'LISTENING_REQUIRED',
                  'groups':groups,'variants':details,'key_sha256':digest(private/'key.json'),
                  'trajectory_hashes':{k:digest(private/(k+'.json')) for k in traj},
                  'perceptual_validation':'PENDING', 'target_audio_read':False}
        st.write_json(private/'report.json',report)
        with (stage/'ratings.csv').open('w',newline='',encoding='utf-8') as f:
            w=csv.DictWriter(f,fieldnames=FIELDS);w.writeheader();w.writerows({'clip':n} for n in sorted(key))
        (stage/'LISTEN.txt').write_text('Оценивайте note и phrase как отдельные группы. Не открывайте private до оценивания.\n'
            'Каждый WAV содержит встроенные повторы; режим repeat не нужен. Между повторами есть пауза.\n'
            'naturalness / violin_identity / bow_motion / preference: 1–5, независимо.\n'
            'В notes запишите дефекты, таймкод, уверенность, различимость вариантов.\n'
            'Смена высоты и длины в части note преднамеренна. Не оценивайте совпадение высоты как натуральность.\n'
            'После заполнения ratings.csv выполните reveal. Синтетический fixture не является тестом скрипки.\n',encoding='utf-8')
        verify(stage);stage.rename(out)
    return {'status':report['status'],'clips':len(key),'groups':groups,'output':str(out)}


def verify(out, manifest=None, recompute=False):
    private=out/'private'; r=json.loads((private/'report.json').read_text()); key=json.loads((private/'key.json').read_text())
    st.need(r['schema']==SCHEMA and digest(private/'key.json')==r['key_sha256'],'bad report/key')
    st.need(set(key.values())==set(LABELS) and len(key)==len(LABELS) and set(key)==set(r['variants'])=={p.name for p in (out/'blind').glob('*.wav')},'bad clip set')
    st.need(set(r['trajectory_hashes'])==set(LABELS)-{'N0','P0'},'bad trajectory set')
    for k,h in r['trajectory_hashes'].items():
        st.need(digest(private/(k+'.json'))==h,'trajectory changed');st.validate(json.loads((private/(k+'.json')).read_text()))
    raw={}
    for name,k in key.items():
        d=r['variants'][name];p=private/(k+'.wav')
        st.need(digest(p)==d['raw_sha256'],'raw changed')
        raw[k]=tp.raw_read(p,d['raw']['frames']);st.need(tp.metrics(raw[k])==d['raw'],'raw metric mismatch')
    duplicates=[]
    for group,prefix in [('note','N'),('phrase','P')]:
        loops,plan=loop_group({k:x for k,x in raw.items() if k.startswith(prefix)})
        g=r['groups'][group];st.need(all(g[k]==v for k,v in plan.items()),'loop plan mismatch')
        st.need(g['frames']>=MIN_CLIP and all(len(x)==g['frames'] for x in loops.values()),'short or mismatched clip')
        expected_level=min(.1,*(.90*active_rms(x)/max(map(abs,x)) for x in loops.values()))
        st.need(g['active_rms_target']==expected_level,'level mismatch'); seen={}
        for name,k in key.items():
            if k not in loops:continue
            d=r['variants'][name];p=out/'blind'/name; x=st.load_audio(p,g['frames']);actual=tp.metrics(x)
            st.need(d['group']==group and digest(p)==d['file_sha256'] and actual==d['listening'] and active_rms(x)==d['listening_active_rms'],'listening file changed')
            st.need(tp.signal_hash([v*d['gain'] for v in loops[k]])==actual['decoded_sha256'],'loop/gain correspondence mismatch')
            st.need(abs(active_rms(x)-g['active_rms_target'])<2e-7 and actual['peak']<=.901 and active_frames(x)>=MIN_ACTIVE,'invalid listening signal')
            h=actual['decoded_sha256']
            if h in seen:duplicates.append([seen[h],name])
            seen[h]=name
    if manifest is not None:
        st.need(digest(manifest)==r['manifest_sha256'],'manifest changed')
        if recompute:
            s,t,info=build(manifest,r['selected_note']['id'],r['selected_note']['index'])
            st.need(all(r[k]==v for k,v in info.items()),'input provenance changed')
            for k,v in t.items():st.need(v==json.loads((private/(k+'.json')).read_text()),'trajectory regeneration mismatch')
            for k,v in s.items():st.need(tp.signal_hash(v)==tp.signal_hash(raw[k]),'source regeneration mismatch')
    return {'status':'PASS','evidence':r['evidence'],'renderer':r['renderer'],'duplicate_clips':duplicates,'perceptual_validation':'PENDING'}


def reveal(out):
    audit=verify(out);key=json.loads((out/'private/key.json').read_text())
    with (out/'ratings.csv').open(newline='',encoding='utf-8') as f:rows=list(csv.DictReader(f))
    st.need(len(rows)==len(key) and {r['clip'] for r in rows}==set(key),'incomplete ratings')
    for r in rows:
        st.need(all(r[k] in ('1','2','3','4','5') for k in FIELDS[1:5]),'rate all fields first')
    result={'status':'LISTENER_RATINGS_RECORDED','audit':audit,'perceptual_validation':'ONE_LISTENER_EXPLORATORY',
            'ratings':[dict(r,variant=key[r['clip']],description=LABELS[key[r['clip']]]) for r in rows],
            'ratings_sha256':digest(out/'ratings.csv'),'no_automatic_naturalness_verdict':True}
    (out/'revealed.json').write_text(json.dumps(result,ensure_ascii=False,indent=2,allow_nan=False)+'\n',encoding='utf-8')
    return result


def main():
    p=argparse.ArgumentParser(description=__doc__); sub=p.add_subparsers(dest='cmd',required=True)
    a=sub.add_parser('prepare');a.add_argument('manifest',type=Path);a.add_argument('output',type=Path);a.add_argument('--donor-id');a.add_argument('--note-index',type=int);a.add_argument('--seed',type=int);a.add_argument('--reference-only',action='store_true')
    a=sub.add_parser('verify');a.add_argument('output',type=Path);a.add_argument('--manifest',type=Path);a.add_argument('--recompute',action='store_true')
    a=sub.add_parser('reveal');a.add_argument('output',type=Path)
    a=p.parse_args()
    if a.cmd=='prepare':r=prepare(a.manifest,a.output,a.donor_id,a.note_index,a.reference_only,a.seed)
    elif a.cmd=='verify':
        st.need(not a.recompute or a.manifest is not None,'--recompute requires manifest');r=verify(a.output,a.manifest,a.recompute)
    else:r=reveal(a.output)
    print(json.dumps(r,ensure_ascii=False,indent=2,allow_nan=False))


if __name__=='__main__':main()
