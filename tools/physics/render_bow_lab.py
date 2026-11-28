#!/usr/bin/env python3
"""Native PH7 listening probes, not calibrated acoustic sound.
All files share one gain. One fixed DC blocker, no other postprocessing.
"""
import argparse, csv, io, json, math, struct, subprocess, wave
from pathlib import Path
ROOT=Path(__file__).resolve().parents[2]
SR=48000

def simulate(kind,gesture,md,seconds):
    args=[kind,'48',str(1/SR),str(round(seconds*SR)),'.3',str(md),'.3','.01','220',gesture]
    run=subprocess.run(['cargo','run','--release','--locked','-q','-p','mcore-physics','--bin','bow-lab','--',*args],cwd=ROOT,check=True,capture_output=True,text=True)
    rows=list(csv.DictReader(io.StringIO(run.stdout)))
    assert len(rows)==round(seconds*SR)
    # The same bridge-force observation for all cases; load modifies dynamics.
    x=[float(r['bridge_N']) for r in rows];assert all(math.isfinite(v) for v in x)
    y=[];prev=state=0.;a=math.exp(-2*math.pi*20/SR)
    for v in x:
        state=a*(state+v-prev);prev=v;y.append(state)
    return y

def main():
    p=argparse.ArgumentParser();p.add_argument('--output-dir',type=Path,required=True);a=p.parse_args();a.output_dir.mkdir(parents=True,exist_ok=True)
    cases=[('01-coulomb','rigid','hold',.3,1.2),('02-weakening','rigid','hold',.15,1.2),('03-sweep','loaded','long-sweep',.15,1.5),('04-repeat','loaded','repeat',.15,.12),('05-repeat-slow','loaded','repeat-slow',.15,.24)]
    files={name:simulate(kind,gesture,md,seconds) for name,kind,gesture,md,seconds in cases}
    peak=max(abs(x) for samples in files.values() for x in samples);assert peak>0;gain=.8/peak
    for name,samples in files.items():
        with wave.open(str(a.output_dir/(name+'.wav')),'wb') as w:
            w.setnchannels(1);w.setsampwidth(2);w.setframerate(SR);w.writeframes(struct.pack('<'+'h'*len(samples),*(round(x*gain*32767) for x in samples)))
    report={'observation':'left tension reaction proxy, not calibrated pressure','sample_rate':SR,'common_gain':gain,'dc_blocker_hz':20,'files':{n:len(s)/SR for n,s in files.items()}}
    (a.output_dir/'report.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))
if __name__=='__main__':main()
