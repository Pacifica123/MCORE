#!/usr/bin/env python3
"""PH9-A: score-guided monophonic harmonic trajectories, standard library only."""
import argparse
import bisect
import json
import math
import struct
import subprocess
from pathlib import Path
from identification import fft, read_wav, digest

ROOT = Path(__file__).resolve().parents[2]
RATE = 48000
HOP = 192
WINDOW = 2048
NFFT = 8192
SCHEMA = 'ph9a-trajectory-v1'


def need(ok, message):
    if not ok:
        raise ValueError(message)


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + '\n', encoding='utf-8')


def load_score(path):
    data = json.loads(path.read_text(encoding='utf-8'))
    need(data['sample_rate'] == RATE, 'score requires 48000 Hz')
    frames = data['frames']
    need(type(frames) is int and 2 <= frames <= RATE * 60, 'score length outside envelope')
    notes = data['notes']
    need(isinstance(notes, list) and 0 < len(notes) <= 256, 'score requires 1..256 notes')
    last = 0
    for n in notes:
        a, b, f = n['start'], n['end'], n['hz']
        need(type(a) is int and type(b) is int and last <= a < b <= frames, 'overlapping or invalid note')
        need(b-a >= 2*HOP and math.isfinite(f) and 100 <= f <= 1200, 'note outside extraction envelope')
        last = b
    return data


def load_audio(path, frames=None):
    fs, x, full, _ = read_wav(path, 0)
    # PH8 reader selects a channel. Refuse stereo rather than silently discard it.
    with path.open('rb') as f:
        head = f.read(12)
        need(head[:4] == b'RIFF', 'RIFF required')
        while True:
            h = f.read(8)
            need(len(h) == 8, 'missing fmt')
            key, size = struct.unpack('<4sI', h)
            if key == b'fmt ':
                need(struct.unpack('<HH', f.read(4))[1] == 1, 'convert to mono explicitly')
                break
            f.seek(size+(size%2), 1)
    need(fs == RATE and not full and max(map(abs, x)) < 1, 'requires unclipped mono 48 kHz WAV')
    need(frames is None or len(x) == frames, 'WAV must have exactly score.frames samples')
    return x


def write_wav(path, x):
    need(bool(x) and all(math.isfinite(v) for v in x), 'invalid samples')
    data = struct.pack('<'+'f'*len(x), *x)
    path.write_bytes(b'RIFF'+struct.pack('<I', 48+len(data))+b'WAVEfmt '+
                     struct.pack('<IHHIIHH',16,3,1,RATE,RATE*4,4,32)+
                     b'fact'+struct.pack('<II',4,len(x))+b'data'+struct.pack('<I',len(data))+data)


def grid(frames, notes):
    # Include note edges so a rest cannot accidentally interpolate across a gate.
    return sorted({0, frames-1, *range(0,frames,HOP),
                   *(j for n in notes for j in (n['start'],n['end']-1,n['start']-1,n['end']) if 0<=j<frames)})


def guide(notes, frame):
    i = bisect.bisect_right([n['start'] for n in notes], frame)-1
    return i if i>=0 and frame<notes[i]['end'] else None


def magnitude(mag, hz):
    k = hz*NFFT/RATE
    i = int(k)
    if i < 1 or i+2 >= len(mag):
        return 0.
    # Quadratic interpolation of magnitudes about nearest bin.
    j = round(k); d = k-j
    a,b,c = mag[j-1:j+2]
    return max(0.,b+.5*d*(c-a)+.5*d*d*(a-2*b+c))


def analyze(x, score, harmonics=26):
    need(1<=harmonics<=64, 'harmonics 1..64')
    notes=score['notes']; frames=score['frames']; need(len(x)==frames,'length mismatch')
    window=[.5-.5*math.cos(math.tau*i/(WINDOW-1)) for i in range(WINDOW)]
    norm=2/sum(window); rows=[]; diagnostic=[]
    for frame in grid(frames,notes):
        ix=guide(notes,frame)
        if ix is None:
            near=min(notes,key=lambda n: min(abs(frame-n['start']),abs(frame-n['end'])))
            rows.append([frame,near['hz'],*[0.]*harmonics]); diagnostic.append(None); continue
        n=notes[ix]; center=frame-WINDOW//2
        # Use actual phrase signal at boundaries; pitch search remains score-guided.
        segment=[x[j]*w if 0<=j<frames else 0. for i,w in enumerate(window) for j in [center+i]]
        mag=[abs(v)*norm for v in fft(segment+[0.]*(NFFT-WINDOW))[:NFFT//2+1]]
        candidates=[n['hz']*2**(c/1200) for c in range(-100,101,4)]
        def strength(f):
            return sum(magnitude(mag,f*h)/math.sqrt(h) for h in range(1,9))
        best=max(range(len(candidates)),key=lambda j:strength(candidates[j]))
        f=candidates[best]
        amps=[magnitude(mag,f*h) if f*h < RATE*.48 else 0. for h in range(1,harmonics+1)]
        # 4 ms boundary fade; contiguous notes retain extracted dynamics, rests silent.
        left=ix==0 or notes[ix-1]['end']!=n['start']
        right=ix==len(notes)-1 or notes[ix+1]['start']!=n['end']
        fade=min(1.,(frame-n['start'])/HOP if left else 1.,(n['end']-1-frame)/HOP if right else 1.)
        rows.append([frame,f,*[a*fade for a in amps]])
        diagnostic.append({'note':ix,'search_boundary':best in (0,len(candidates)-1),'peak_amplitude':max(amps)})
    return {'schema':SCHEMA,'sample_rate':RATE,'frames':frames,'harmonics':harmonics,'knots':rows,
            'analysis':{'window':WINDOW,'fft':NFFT,'hop':HOP,'pitch_search_cents':100,'diagnostics':diagnostic}}


def validate(t):
    need(t['schema']==SCHEMA and t['sample_rate']==RATE,'unknown trajectory format')
    frames=t['frames']; h=t['harmonics']; rows=t['knots']
    need(type(frames) is int and 2<=frames<=RATE*60 and type(h) is int and 1<=h<=64,'invalid dimensions')
    need(2<=len(rows)<=frames and rows[0][0]==0 and rows[-1][0]==frames-1,'missing trajectory endpoints')
    prev=-1
    for r in rows:
        need(len(r)==2+h and type(r[0]) is int and prev<r[0]<frames,'invalid knot order')
        need(all(math.isfinite(v) for v in r[1:]) and 0<r[1]<.45*RATE and all(0<=v<=16 for v in r[2:]),'invalid controls')
        prev=r[0]
    return t


def sample_rows(rows, frame):
    j=bisect.bisect_right(rows,frame,key=lambda r:r[0])-1
    if j<0: return rows[0][1:]
    if j>=len(rows)-1: return rows[-1][1:]
    a,b=rows[j:j+2]; w=(frame-a[0])/(b[0]-a[0])
    return [u+w*(v-u) for u,v in zip(a[1:],b[1:])]


def python_render(t):
    validate(t); out=[]; phase=0.; prev=t['knots'][0][1]; offsets=[1.6*math.sin(i*1.84) for i in range(t['harmonics'])]
    for i in range(t['frames']):
        f,*amps=sample_rows(t['knots'],i)
        if i: phase=(phase+math.tau*(prev+f)/(2*RATE))%math.tau
        prev=f; val=0.
        for h,(a,offset) in enumerate(zip(amps,offsets),1):
            w=max(0.,min(1.,(.48-h*f/RATE)/.03)); val+=a*w*w*(3-2*w)*math.sin(h*phase+offset)
        out.append(val)
    return out


def render(t, path, native=True):
    validate(t)
    if not native:
        write_wav(path,python_render(t)); return
    tsv=path.with_suffix('.tsv')
    tsv.write_text('\n'.join('\t'.join(str(v) for v in r) for r in t['knots'])+'\n')
    subprocess.run(['cargo','run','--release','--locked','-q','-p','mcore-physics','--bin','spectral-lab','--',str(RATE),str(t['frames']),str(tsv.resolve()),str(path.resolve())],cwd=ROOT,check=True)


def modify(t, score, count=None, flat_pitch=False, flat_shape=False):
    validate(t); need(t['frames']==score['frames'],'score/trajectory mismatch')
    h=count if count is not None else t['harmonics']; need(1<=h<=t['harmonics'],'invalid harmonic count')
    rows=[r[:h+2] for r in t['knots']]; notes=score['notes']
    for i,n in enumerate(notes):
        group=[r for r in rows if n['start']<=r[0]<n['end']]
        if not group: continue
        shapes=[]
        for r in group:
            norm=math.sqrt(sum(a*a for a in r[2:]));
            if norm>1e-12: shapes.append([a/norm for a in r[2:]])
        shape=[sum(s[j] for s in shapes)/len(shapes) for j in range(h)] if shapes else [0.]*h
        norm=math.sqrt(sum(a*a for a in shape)); shape=[a/norm for a in shape] if norm else shape
        for r in group:
            if flat_pitch:r[1]=n['hz']
            if flat_shape:
                mag=math.sqrt(sum(a*a for a in r[2:]));r[2:]=[mag*a for a in shape]
    return validate({'schema':SCHEMA,'sample_rate':RATE,'frames':t['frames'],'harmonics':h,'knots':rows,
                     'transformation':{'harmonics':h,'flat_pitch':flat_pitch,'flat_shape':flat_shape}})


def main():
    p=argparse.ArgumentParser(description=__doc__); sub=p.add_subparsers(dest='cmd',required=True)
    a=sub.add_parser('extract');a.add_argument('wav',type=Path);a.add_argument('score',type=Path);a.add_argument('output',type=Path);a.add_argument('--harmonics',type=int,default=26)
    a=sub.add_parser('render');a.add_argument('trajectory',type=Path);a.add_argument('output',type=Path)
    a=sub.add_parser('modify');a.add_argument('trajectory',type=Path);a.add_argument('score',type=Path);a.add_argument('output',type=Path);a.add_argument('--harmonics',type=int);a.add_argument('--flat-pitch',action='store_true');a.add_argument('--flat-shape',action='store_true')
    args=p.parse_args()
    if args.cmd=='extract':
        score=load_score(args.score); t=analyze(load_audio(args.wav,score['frames']),score,args.harmonics)
        t['source_sha256']=digest(args.wav);t['score_sha256']=digest(args.score);write_json(args.output,t)
    elif args.cmd=='modify':write_json(args.output,modify(json.loads(args.trajectory.read_text()),load_score(args.score),args.harmonics,args.flat_pitch,args.flat_shape))
    else:render(json.loads(args.trajectory.read_text()),args.output)

if __name__=='__main__':main()
