#!/usr/bin/env python3
"""Optional adapter for the original, audio-containing Astra PH8-R archive.
Requires ffmpeg only for import. New passage after the first 24 notes; VSCO donors.
No downloads; no claim that a later passage is a new independent recording session.
"""
import argparse
import csv
import json
import math
import re
import struct
import subprocess
import tempfile
from pathlib import Path
import spectral_trajectory as st
from transfer_performance import fade, rms
from identification import digest


def decode(path):
    data=subprocess.check_output(['ffmpeg','-v','error','-i',str(path),'-map','0:a:0','-ac','1','-ar',str(st.RATE),'-f','f32le','-'])
    st.need(len(data)>0 and len(data)%4==0,'empty/truncated decoded source')
    x=list(struct.unpack('<'+'f'*(len(data)//4),data));st.need(all(math.isfinite(v) for v in x),'nonfinite decoded source');return x


def safe_gain(x):
    peak=max(map(abs,x));st.need(peak>1e-8,'silent source');gain=min(1.,.95/peak)
    return [v*gain for v in x],gain,peak


def midi_hz(n):return 440*2**((n-69)/12)


def import_lab(lab,out,first,count,layer):
    st.need(first>=24 and 2<=count<=32,'choose a new passage: zero-based first >=24; count 2..32')
    inputs=lab/'inputs';record=inputs/'performance.mp3';takes=inputs/'takes'
    st.need(record.is_file() and takes.is_dir(),'original PH8 audio missing: need lab/inputs/performance.mp3 and lab/inputs/takes/*.wav (cleaned archive is insufficient)')
    st.need(not out.exists(),'output directory must not exist')
    with (inputs/'align.csv').open(newline='') as f:align=list(csv.DictReader(f))
    with (inputs/'notes.csv').open(newline='') as f:notes=list(csv.DictReader(f))
    st.need(len(align)==len(notes) and first+count<=len(notes),'annotation lengths mismatch or passage out of range')
    # Interior note boundaries use onsets, not short gaps of coarse annotation.
    begins=[round(float(r['start'])*st.RATE) for r in align[first:first+count]];end=round(float(align[first+count-1]['end'])*st.RATE)
    start=begins[0];frames=end-start
    st.need(0<frames<=15*st.RATE,'passage too long')
    score={'sample_rate':st.RATE,'frames':frames,'notes':[{'start':a-start,'end':b-start,'hz':midi_hz(int(n['pitch']))} for a,b,n in zip(begins,begins[1:]+[end],notes[first:first+count])]}
    candidates=[]
    for p in sorted(takes.glob('*.wav')):
        match=re.fullmatch(r'LLVln_ArcoVib_([A-G])([#b]?)(\d)_([pf])\.wav',p.name,re.I)
        if not match or match[4].lower()!=layer:continue
        pitch=(int(match[3])+1)*12+{'C':0,'D':2,'E':4,'F':5,'G':7,'A':9,'B':11}[match[1].upper()]+{'':0,'#':1,'b':-1}[match[2]]
        candidates.append((p,pitch))
    st.need(bool(candidates),'no VSCO donor files with requested layer '+layer)
    # Selection is based on written pitches alone, before the target audio is decoded.
    selected=sorted({min(candidates,key=lambda q:(abs(q[1]-int(n['pitch'])),q[0].name)) for n in notes[first:first+count]})
    st.need(all(abs(q[1]-int(n['pitch']))<=12 for n in notes[first:first+count] for q in [min(selected,key=lambda q:abs(q[1]-int(n['pitch'])))]),'no nearby donor')
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.ph9-import-',dir=out.parent) as tmp:
        root=Path(tmp)/'inputs';root.mkdir();donors=[]
        for p,pitch in selected:
            x=decode(p);size=480;levels=[rms(x[i:i+size]) for i in range(0,len(x),size)];threshold=max(levels)*.025
            active=[i for i,v in enumerate(levels) if v>threshold];st.need(bool(active),'silent donor '+p.name)
            a=max(0,active[0]*size-240);b=min(len(x),(active[-1]+1)*size+240,a+round(2.5*st.RATE));x,gain,peak=safe_gain(x[a:b]);x=fade(x)
            name=p.stem;wav=name+'.wav';sname=name+'.score.json';st.write_wav(root/wav,x)
            st.write_json(root/sname,{'sample_rate':st.RATE,'frames':len(x),'notes':[{'start':0,'end':len(x),'hz':midi_hz(pitch)}]})
            donors.append({'id':name,'group':'VSCO2CE-solo-violin-arco-vib','wav':wav,'score':sname,
                           'origin':{'source_name':p.name,'sha256':digest(p),'decoded_interval_frames':[a,b],'gain':gain,'input_peak':peak,'license':'CC0 (see original VSCO-CC0.txt)'}})
        x=decode(record);st.need(0<=start<end<=len(x),'target audio outside annotation');x,gain,peak=safe_gain(x[start:end]);x=fade(x)
        st.write_wav(root/'target.wav',x);st.write_json(root/'target.score.json',score)
        m={'schema':'ph9a-transfer-v1','evidence':'recorded','independent_donors_declared':True,'target':{'id':'garner-bwv1002-mov2-passage-'+str(first),'group':'garner-bwv1002-mov2','wav':'target.wav','score':'target.score.json',
           'origin':{'source_name':record.name,'sha256':digest(record),'note_range_zero_based':[first,first+count],'decoded_interval_frames':[start,end],
                     'gain':gain,'input_peak':peak,'credit':'John Garner, Bach BWV 1002 Double after Allemanda, CC BY 3.0','license_url':'https://creativecommons.org/licenses/by/3.0/',
                     'alignment_sha256':digest(inputs/'align.csv'),'notes_sha256':digest(inputs/'notes.csv')}},'donors':donors,
           'scope':'unheard later passage from PH8 source recording, not a new recording session; donor recordings from separate VSCO source; approximate aligned onset timing'}
        st.write_json(root/'manifest.json',m)
        for name in ('Garner-LICENSE','VSCO-CC0.txt'):
            p=inputs/name
            if p.is_file():(root/name).write_bytes(p.read_bytes())
        st.load_score(root/'target.score.json')
        root.rename(out)
    return out/'manifest.json'


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('lab',type=Path,help='path to original archive lab directory');p.add_argument('output',type=Path);p.add_argument('--first',type=int,default=24);p.add_argument('--count',type=int,default=8);p.add_argument('--layer',choices=('p','f'),default='f');a=p.parse_args()
    print(json.dumps({'manifest':str(import_lab(a.lab,a.output,a.first,a.count,a.layer)),'scope':'later passage, not independent session'},indent=2))

if __name__=='__main__':main()
