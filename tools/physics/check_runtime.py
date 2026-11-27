#!/usr/bin/env python3
"""PH5: compare native DSL->scheduler->PH4->mixer->WAV against dense oracle.
No third-party packages. --oracle-self-test exercises reference only.
"""
import argparse
import array
import json
import math
import re
import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path
from check_coupling import inverse, mv, dot

ROOT = Path(__file__).resolve().parents[2]
EXAMPLE = ROOT / 'examples/physics-runtime'
RATE = 48000
TAIL = 2400
FRAMES = 7500 + TAIL


def force(frame, gates):
    for on, off, amp, a, b in gates:
        if on <= frame < off:
            x = frame - on + .5
            duration = off - on
            r = min(1., min(x, duration-x) / min(.001*RATE, duration/2))
            return .01*amp*(a+(b-a)*x/duration)*(.5-.5*math.cos(math.pi*r))
    return 0.


def reference(hz, gates, frames=FRAMES):
    """Independent monolithic string/body/contact matrix in SI units."""
    n=16; L=.65; mu=.004; h=L/n; speed=4*L*hz
    sub=max(1, math.ceil(speed*n/(L*RATE*.8))); dt=1/(RATE*sub)
    m=[mu*h]*(n-1)+[mu*h/2]; bm=.012; bk=bm*(2*math.pi*137)**2; bc=2*bm*2*math.pi*137*.025
    k=120.; c=.025; r=.03; z=c+.5*dt*k
    a=[[0.]*n for _ in range(n)]
    for i in range(n):
        a[i][i]=2/h**2
        if i: a[i][i-1]=(-2 if i==n-1 else -1)/h**2
        if i<n-1: a[i][i+1]=-1/h**2
    g=[max(0.,1-abs((i+1)-n*.313)) for i in range(n)]
    matrix=[[0.]*(n+2) for _ in range(n+2)]
    for i in range(n):
        for j in range(n): matrix[i][j]=(1+dt*5 if i==j else 0)+dt*.001*a[i][j]
    matrix[n-1][-1]=dt/(2*m[-1])
    matrix[n][n]=bm+dt*(bc+r)/2+dt*dt*bk/4
    matrix[n][-1]=-dt/2
    matrix[-1][n-1]=-z;matrix[-1][n]=z;matrix[-1][-1]=1
    inv=inverse(matrix)
    q=p=[0.]*n; bq=bv=0.; out=[]
    for frame in range(frames):
        f=force(frame,gates); avg=0.
        if frame < gates[0][0]: out.append(0.); continue
        for _ in range(sub):
            accel=mv(a,q)
            rhs=[(x-y)/dt+dt/2*(f*w/mi-speed*speed*ac) for x,y,w,mi,ac in zip(q,p,g,m,accel)]
            rhs += [bm*bv-dt*bk*bq/2, k*(.5*(q[-1]+p[-1])-bq)]
            v=mv(inv,rhs);mid=v[n]
            q,p=[x+2*dt*vi for x,vi in zip(p,v[:n])],q
            bq+=dt*mid;bv=2*mid-bv;avg+=mid
        out.append(240*avg/sub/math.sqrt(2))
    return out


LOW=[(1500,3000,.75,.25,1.),(4500,6000,.5,1.,.5)]
HIGH=[(6000,7500,.6,1.,1.)]


def expected():
    low=LOW; high=HIGH
    a=reference(110.,low);b=reference(110*2**(52/19),high)
    result=[x+y for x,y in zip(a,b)]
    assert not any(result[:1500])
    assert max(map(abs,result[3000:4500]))>1e-6, 'lost physical state after gate'
    assert max(map(abs,result[7500:]))>1e-6
    reset=reference(110.,low[1:])
    assert max(abs(x-y) for x,y in zip(a[4500:6000],reset[4500:6000]))>1e-6, 'retrigger must retain residual state'
    return result


def isolation_references(ref):
    # PH5 is linear and time invariant. Splitting sequential force gates
    # across identical independent resonators preserves the summed waveform.
    first=reference(110.,LOW[:1]); again=reference(110.,LOW[1:])
    high=reference(110*2**(52/19),HIGH)
    separate=[x+y+z for x,y,z in zip(first,again,high)]
    linearity_error=compare(separate,ref)
    # Simultaneous equal-pitch gates are a distinguishing experiment:
    # two tracks may own them, one resonator may not. Verify both contributions.
    simultaneous=reference(110.,[(1500,3000,*LOW[1][2:])])
    overlap=[x+y+z for x,y,z in zip(first,simultaneous,high)]
    assert 1e-6<max(map(abs,overlap))<.5
    for dropped in ([x+z for x,z in zip(first,high)],
                    [y+z for y,z in zip(simultaneous,high)]):
        try: compare(dropped,overlap)
        except AssertionError: pass
        else: raise AssertionError('missing track contribution accepted')
    return separate,overlap,linearity_error


def invoke(args, valid=True):
    proc=subprocess.run(['cargo','run','--locked','--quiet','--release','-p','mcore-cli','--',*map(str,args)],cwd=ROOT,capture_output=True,text=True,timeout=300)
    log=proc.stdout+proc.stderr
    assert (proc.returncode==0)==valid,log
    return log


def read_wav(path):
    raw=path.read_bytes(); assert raw[:4]==b'RIFF' and raw[8:12]==b'WAVE'
    offset=12; samples=None; fmt=None
    while offset+8<=len(raw):
        key=raw[offset:offset+4];size=struct.unpack_from('<I',raw,offset+4)[0];chunk=raw[offset+8:offset+8+size]
        if key==b'fmt ': fmt=struct.unpack_from('<HHI',chunk)
        if key==b'data':
            samples=array.array('f');samples.frombytes(chunk)
            if sys.byteorder!='little':samples.byteswap()
        offset+=8+size+(size%2)
    assert fmt==(3,2,RATE) and samples is not None and len(samples)==FRAMES*2
    assert all(math.isfinite(x) and abs(x)<1 for x in samples)
    assert all(a==b for a,b in zip(samples[::2],samples[1::2]))
    return samples[::2]


def compare(actual,ref):
    assert len(actual)==len(ref)
    peak=max(map(abs,ref));err=max(abs(a-b) for a,b in zip(actual,ref))
    assert err<=max(2e-9,peak*3e-5), (err,peak)
    return err


def main():
    ap=argparse.ArgumentParser();ap.add_argument('--oracle-self-test',action='store_true');args=ap.parse_args()
    ref=expected();assert 1e-6<max(map(abs,ref))<.5
    # Corruption witness: zeroing residual state in a gap must fail comparison.
    corrupt=ref.copy();corrupt[3000:4500]=[0.]*1500
    try: compare(corrupt,ref)
    except AssertionError: pass
    else: raise AssertionError('zeroed tail accepted')
    report={'status':'PASS','mode':'oracle-self-test' if args.oracle_self_test else 'native','frames':len(ref),'reference_peak':max(map(abs,ref)),'reference_gap_peak':max(map(abs,ref[3000:4500])),'reference_tail_peak':max(map(abs,ref[7500:]))}
    separate_ref,overlap_ref,linearity_error=isolation_references(ref)
    report['linear_superposition_error']=linearity_error
    report['overlap_reference_peak']=max(map(abs,overlap_ref))
    report['missing_track_mutations_rejected']=2
    if not args.oracle_self_test:
        with tempfile.TemporaryDirectory() as td:
            root=Path(td); results=[]
            def render(project,block=256,valid=True):
                target=root/'render.wav'
                out=invoke(['render',project,'--sample-rate',RATE,'--block-size',block,'--voices',1,'--format','float32','--tail-frames',TAIL,'--output',target,'--force'],valid)
                if not valid:return out
                match=re.search(r'overload (\d+) sample\(s\), clipped (\d+) sample\(s\), started (\d+) note\(s\), stolen (\d+) voice\(s\)',out)
                assert match and list(map(int,match.groups()))==[0,0,3,0],out
                return read_wav(target)
            for block in (64,256,1024):
                result=render(EXAMPLE,block);results.append(result);report[f'error_b{block}']=compare(result,ref)
            assert results[0]==results[1]==results[2], 'block-size dependence'
            project=root/'case';shutil.copytree(EXAMPLE,project);entry=project/'score/main.mcore';score=entry.read_text()
            # Independent track identity: split repeated pitch to another track.
            split=score.replace('    event again', '}\ntrack other(clock: main, tuning: t, instrument: lab) -> master {\n    event again')
            entry.write_text(split);separate=render(project)
            report['separate_track_error']=compare(separate,separate_ref)
            report['sequential_superposition_error']=compare(separate,results[0])
            # Same pitch, same time, same instrument and bus, distinct tracks:
            # this must succeed even though a single resonator rejects overlap.
            entry.write_text(split.replace('at 3/16','at 1/16'))
            report['overlapping_tracks_error']=compare(render(project),overlap_ref)
            entry.write_text(score.replace('at 3/16','at 1/16'))
            rejection=render(project,valid=False)
            assert 'overlapping gates on one PH5 resonator' in rejection,rejection
            # Equivalent times in a derived clock must give exactly the same samples.
            doubled=score.replace('instrument lab =','clock fast = main.rate(2/1).phase(0)\ninstrument lab =').replace('clock: main','clock: fast').replace('at 1/16','at 1/8').replace('at 3/16','at 3/8').replace('at 1/4','at 1/2').replace('duration: 1/16','duration: 1/8')
            entry.write_text(doubled);assert render(project)==results[0], 'clock mapping differs'
            # Mixer must process PH samples, not bypass them.
            entry.write_text(score.replace('master(gain: 1,','master(gain: 1/2,'));compare(render(project),[.5*x for x in ref])
            # Invalid domain and scheduler boundaries.
            for bad,reason in [(score.replace('note(52,','note(100,'),'pitch'),(score.replace('velocity: 3/4,','velocity: 3/4, pan: 1,'),'pan')]:
                entry.write_text(bad);render(project,valid=False)
            # Probe is an offline headless backend; it must accept PH.
            entry.write_text(score)
            log=invoke(['probe',project,'--sample-rate',RATE,'--block-size',256,'--voices',8])
            assert 'started 3 note(s), stolen 0 voice(s)' in log,log
            report['block_invariant']=True;report['clock_equivalence']=True;report['track_isolation']=True;report['mixer_gain']=True;report['negative_cases']=3;report['headless_probe']=True
    print(json.dumps(report,indent=2))

if __name__=='__main__': main()
