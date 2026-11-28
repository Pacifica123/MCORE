#!/usr/bin/env python3
"""PH9-A Transfer of Performance: A/B/C/D/E, frozen donor-only candidate, blind listening.
No audio downloads, no automatic verdict about naturalness. See docs/physics/spectral-trajectories.md.
"""
import argparse
import csv
import hashlib
import io
import json
import math
import random
import secrets
import struct
import subprocess
import tempfile
from pathlib import Path
import spectral_trajectory as st
from identification import digest, read_wav

LABELS = {'A':'target recording','B':'target harmonic reconstruction',
          'C':'donor-only spectral transfer','D':'donor sample playback','E':'PH7 bridge observation'}
FIELDS = ['clip','naturalness_1_5','violin_identity_1_5','bow_motion_1_5','preference_1_5','notes']


def rms(x):
    return math.sqrt(math.fsum(v*v for v in x)/len(x))


def signal_hash(x):
    return hashlib.sha256(struct.pack('<'+'f'*len(x),*x)).hexdigest()


def fade(x, n=192):
    n=min(n,len(x)//2)
    return [v*min(1.,i/max(1,n),(len(x)-1-i)/max(1,n)) for i,v in enumerate(x)]


def load_inputs(path):
    m=json.loads(path.read_text(encoding='utf-8')); st.need(m['schema']=='ph9a-transfer-v1','unknown manifest')
    root=path.resolve().parent
    st.need(m['evidence'] in ('synthetic','recorded'),'evidence must be synthetic or recorded')
    st.need(m.get('independent_donors_declared') is True,'declare independent donor recordings')
    st.need(isinstance(m['donors'],list) and 0<len(m['donors'])<=64,'need 1..64 donor recordings')
    entries=[]; ids=set()
    for entry in [m['target'],*m['donors']]:
        r=dict(entry)
        st.need(isinstance(r['id'],str) and r['id'] and r['id'] not in ids,'duplicate/empty recording id')
        st.need(isinstance(r['group'],str) and r['group'],'empty provenance group')
        ids.add(r['id'])
        r['wav_path']=(root/r['wav']).resolve();r['score_path']=(root/r['score']).resolve();r['score_data']=st.load_score(r['score_path'])
        st.need(r['wav_path'].is_file(),'missing recording '+str(r['wav_path']))
        entries.append(r)
    target,*donors=entries
    st.need(all(d['group']!=target['group'] for d in donors),'target group reused in donor bank')
    st.need(len({r['wav_path'] for r in entries})==len(entries),'recording path reused')
    score=target['score_data'];st.need(score['frames']<=15*st.RATE and len(score['notes'])<=32,'transfer target limit 15 s / 32 notes')
    st.need(all(n['end']-n['start']<=2*st.RATE for n in score['notes']),'PH7 reference limit: 2 s per note')
    return m,target,donors


def donor_bank(donors,harmonics):
    bank=[]; provenance=[]; seen=set()
    for d in donors:
        s=d['score_data']; x=st.load_audio(d['wav_path'],s['frames']); h=signal_hash(x)
        st.need(h not in seen,'duplicate decoded donor recording');seen.add(h)
        t=st.analyze(x,s,harmonics)
        provenance.append({'id':d['id'],'group':d['group'],'wav_sha256':digest(d['wav_path']),
                           'decoded_sha256':h,'score_sha256':digest(d['score_path'])})
        for i,n in enumerate(s['notes']):
            rows=[r for r in t['knots'] if n['start']<=r[0]<n['end']]
            part=x[n['start']:n['end']]
            if rms(part)>1e-6 and len(rows)>=2:
                bank.append({'id':d['id'],'note_index':i,'note':n,'rows':rows,'audio':part})
    st.need(bool(bank),'no usable donor notes');return bank,provenance


def choose(bank,n):
    dur=n['end']-n['start']
    def order(d):
        q=d['note']; ratio=n['hz']/q['hz']; length=q['end']-q['start']
        return (abs(math.log2(ratio)),length/ratio<dur,abs(math.log(length/dur)),d['id'],d['note_index'])
    d=min(bank,key=order)
    st.need(abs(math.log2(n['hz']/d['note']['hz']))<=1.,'no donor within one octave')
    return d


def transfer(score, bank, harmonics):
    notes=score['notes']; selected=[choose(bank,n) for n in notes]; rows=[]; mapping=[]
    for n,d in zip(notes,selected):
        q=d['note']; length=n['end']-n['start']; dl=q['end']-q['start']; ratio=n['hz']/q['hz']
        mapping.append({'donor':d['id'],'donor_note':d['note_index'],'target_hz':n['hz'],'donor_hz':q['hz'],
                        'pitch_ratio':ratio,'duration_ratio':length/dl,'sampler_coverage':min(1.,dl/ratio/length)})
    for frame in st.grid(score['frames'],notes):
        i=st.guide(notes,frame)
        if i is None:
            n=min(notes,key=lambda n:min(abs(frame-n['start']),abs(frame-n['end'])))
            rows.append([frame,n['hz'],*[0.]*harmonics]);continue
        n,d=notes[i],selected[i];q=d['note'];length=n['end']-n['start'];dl=q['end']-q['start']
        # Normalized time warp is intentionally simple; it changes vibrato rate.
        pos=q['start']+(frame-n['start'])*(dl-1)/(length-1)
        f,*amp=st.sample_rows(d['rows'],pos)
        edge=min(1.,(frame-n['start'])/st.HOP,(n['end']-1-frame)/st.HOP)
        rows.append([frame,f*n['hz']/q['hz'],*[v*edge for v in amp]])
    t={'schema':st.SCHEMA,'sample_rate':st.RATE,'frames':score['frames'],'harmonics':harmonics,'knots':rows,
       'transfer':{'algorithm':'nearest nominal pitch; normalized note time; relative cents; no target audio', 'mapping':mapping}}
    return st.validate(t),selected


def sampler(score,selected):
    out=[0.]*score['frames']
    for n,d in zip(score['notes'],selected):
        x=d['audio'];ratio=n['hz']/d['note']['hz']; length=n['end']-n['start']; y=[]
        # Windowed sinc, lowpass when speeding up. No artificial looping.
        cutoff=min(1.,1/ratio)*.94; half=12
        for i in range(length):
            pos=i*ratio
            if pos>=len(x):y.append(0.);continue
            base=math.floor(pos); v=0.; weight=0.
            for j in range(base-half+1,base+half+1):
                z=pos-j
                if abs(z)>=half:continue
                kernel=cutoff*(1. if z==0 else math.sin(math.pi*cutoff*z)/(math.pi*cutoff*z))*(.5+.5*math.cos(math.pi*z/half))
                weight+=kernel
                if 0<=j<len(x):v+=kernel*x[j]
            y.append((v/weight if abs(weight)>1e-12 else 0.)*min(1.,max(0.,(len(x)-1-pos)/(st.HOP*ratio))))
        out[n['start']:n['end']]=fade(y)
    return out


def physical(score):
    out=[0.]*score['frames'];cache={}
    for n in score['notes']:
        count=n['end']-n['start'];key=(n['hz'],count)
        if key not in cache:
            args=['rigid','32',str(1/96000),str(count*2),'.3','.15','.3','.01',str(n['hz']),'hold']
            p=subprocess.run(['cargo','run','--release','--locked','-q','-p','mcore-physics','--bin','bow-lab','--',*args],cwd=st.ROOT,check=True,capture_output=True,text=True)
            raw=[float(r['bridge_N']) for r in csv.DictReader(io.StringIO(p.stdout))]
            st.need(len(raw)==count*2 and all(math.isfinite(v) for v in raw),'PH7 trace invalid')
            # Symmetric windowed-sinc lowpass for 2:1 decimation, then fixed 20 Hz DC blocker.
            h=[(.45 if j==0 else math.sin(math.pi*.45*j)/(math.pi*j))*(.5+.5*math.cos(math.pi*j/24)) for j in range(-24,25)]; scale=sum(h)
            y=[];a=math.exp(-math.tau*20/st.RATE);prev=state=0.
            for i in range(0,len(raw),2):
                v=sum(w*raw[i+j] for j,w in zip(range(-24,25),h) if 0<=i+j<len(raw))/scale
                state=a*(state+v-prev);prev=v;y.append(state)
            cache[key]=fade(y)
        out[n['start']:n['end']]=cache[key]
    return out


def raw_read(path,frames):
    fs,x,_,_=read_wav(path,0);st.need(fs==st.RATE and len(x)==frames and all(math.isfinite(v) for v in x),'raw render invalid');return x


def metrics(x):
    return {'frames':len(x),'rms':rms(x),'peak':max(map(abs,x)),'decoded_sha256':signal_hash(x)}


def trajectory_comparison(b,c,score):
    """Diagnostic after C has been frozen; never used for donor selection."""
    def shape(amp):
        energy=sum(v*v for v in amp)
        return [v/math.sqrt(energy) for v in amp] if energy>1e-16 else None
    out=[]
    for n in score['notes']:
        errors=[];distances=[];motion_b=[];motion_c=[];prev_b=prev_c=None
        for i in range(n['start']+st.HOP,n['end']-st.HOP,st.HOP):
            f,*a=st.sample_rows(b['knots'],i);g,*d=st.sample_rows(c['knots'],i)
            sa,sb=shape(a),shape(d)
            if sa is None or sb is None:continue
            errors.append(abs(1200*math.log2(g/f)))
            distances.append(math.sqrt(.5*sum((x-y)**2 for x,y in zip(sa,sb))))
            if prev_b is not None:
                motion_b.append(math.sqrt(.5*sum((x-y)**2 for x,y in zip(sa,prev_b))))
                motion_c.append(math.sqrt(.5*sum((x-y)**2 for x,y in zip(sb,prev_c))))
            prev_b,prev_c=sa,sb
        mean=lambda v:sum(v)/len(v) if v else None
        out.append({'start':n['start'],'hz':n['hz'],'compared_frames':len(errors),
                    'pitch_absolute_difference_cents':mean(errors),'harmonic_power_hellinger':mean(distances),
                    'successive_shape_change_B':mean(motion_b),'successive_shape_change_C':mean(motion_c)})
    return out


def pitch_summary(t,score):
    out=[]
    diagnostics=t.get('analysis',{}).get('diagnostics')
    for i,n in enumerate(score['notes']):
        rows=[(j,r) for j,r in enumerate(t['knots']) if n['start']+st.HOP<=r[0]<n['end']-st.HOP and max(r[2:])>1e-6]
        cents=sorted(1200*math.log2(r[1]/n['hz']) for _,r in rows)
        out.append({'note':i,'nominal_hz':n['hz'],'voiced_knots':len(rows),'median_cents':cents[len(cents)//2] if cents else None,
                    'search_boundary_fraction':sum(bool(diagnostics[j] and diagnostics[j]['search_boundary']) for j,_ in rows)/len(rows) if diagnostics and rows else None})
    return out


def prepare(manifest,out,harmonics=26,reference_only=False,seed=None):
    st.need(not out.exists(),'output directory must not exist')
    m,target,donors=load_inputs(manifest);score=target['score_data']
    st.need(not reference_only or m['evidence']=='synthetic','Python reference-only mode is for synthetic qualification, not listening evidence')
    out.parent.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='.ph9a-',dir=out.parent) as tmp:
        stage=Path(tmp)/'run';stage.mkdir();private=stage/'private';private.mkdir();blind=stage/'blind';blind.mkdir()
        bank,prov=donor_bank(donors,harmonics)
        c,selected=transfer(score,bank,harmonics);st.write_json(private/'C.json',c)
        st.render(c,private/'C.wav',native=not reference_only)
        frozen={'trajectory_sha256':digest(private/'C.json'),'render_sha256':digest(private/'C.wav'),
                'target_score_sha256':digest(target['score_path']),'donors':prov,'algorithm':'donor-only before target audio read'}
        st.write_json(private/'C-frozen.json',frozen)
        d=sampler(score,selected)
        # Target WAV is first decoded here, after C and its freeze record exist.
        a=st.load_audio(target['wav_path'],score['frames']);target_hash=signal_hash(a)
        st.need(target_hash not in {p['decoded_sha256'] for p in prov},'target duplicated in donor bank')
        b=st.analyze(a,score,harmonics);st.write_json(private/'B.json',b);st.render(b,private/'B.wav',native=not reference_only)
        signals={'A':a,'B':raw_read(private/'B.wav',score['frames']),'C':raw_read(private/'C.wav',score['frames']),'D':d}
        # Reference-only mode must not impersonate a native PH7 recording.
        if not reference_only:signals['E']=physical(score)
        for k in signals:
            if k not in ('B','C'):st.write_wav(private/(k+'.wav'),signals[k])
            signals[k]=raw_read(private/(k+'.wav'),score['frames'])
        st.need(all(rms(x)>1e-8 and len(x)==score['frames'] for x in signals.values()),'silent or length-mismatched variant')
        st.need(len({signal_hash(x) for x in signals.values()})==len(signals),'duplicate variant')
        # One common RMS target; preserve dynamics, no limiter/compression. Lower all if necessary.
        level=min(.1,*(.90*rms(x)/max(map(abs,x)) for x in signals.values()))
        keys=list(signals);random.Random(seed if seed is not None else secrets.randbits(128)).shuffle(keys)
        key={};details={}
        for i,k in enumerate(keys,1):
            name=f'clip-{i:02d}.wav';x=signals[k];gain=level/rms(x);y=[v*gain for v in x]
            st.write_wav(blind/name,y);decoded=st.load_audio(blind/name,score['frames'])
            key[name]=k;details[name]={'file_sha256':digest(blind/name),'raw_file_sha256':digest(private/(k+'.wav')),'gain':gain,'raw':metrics(x),'listening':metrics(decoded)}
        st.write_json(private/'key.json',key)
        (private/'input-manifest.json').write_bytes(manifest.read_bytes())
        pitch={'B_controls':pitch_summary(b,score),'C_controls':pitch_summary(c,score)}
        for variant in ('D','E'):
            if variant in signals:pitch[variant+'_audio']=pitch_summary(st.analyze(signals[variant],score,8),score)
        report={'schema':'ph9a-transfer-report-v1','evidence':m['evidence'],'renderer':'python_reference' if reference_only else 'native_rust',
                'status':'SYNTHETIC_FIXTURE_ONLY' if m['evidence']=='synthetic' else 'LISTENING_REQUIRED',
                'manifest_sha256':digest(manifest),'target':{'id':target['id'],'group':target['group'],'wav_sha256':digest(target['wav_path']),
                'decoded_sha256':target_hash,'score_sha256':digest(target['score_path'])},'freeze':frozen,
                'frames':score['frames'],'sample_rate':st.RATE,'rms_target':level,'harmonics':harmonics,'variants':details,
                'key_sha256':digest(private/'key.json'),'freeze_sha256':digest(private/'C-frozen.json'),
                'B_trajectory_sha256':digest(private/'B.json'),'B_render_sha256':digest(private/'B.wav'),
                'mapping':c['transfer']['mapping'],'guided_pitch_diagnostics':pitch,'postfreeze_B_C_diagnostics':trajectory_comparison(b,c,score),'physical_validation':'NOT_ESTABLISHED','perceptual_validation':'PENDING',
                'limitations':['RMS matched, not LUFS','declared donor independence, not proof against excerpts or derived recordings',
                'C warps time including vibrato and uses donor harmonic amplitudes directly','D speed changes attack and vibrato; short donor tails are zero-padded',
                'E isolated per-note rigid PH7, nominal tuning uncorrected, bridge force not calibrated pressure','target score supplies shared timing, not target audio features to C','C raw candidate frozen; listening gain depends on all clips; guided pitch diagnostic can saturate at search bounds']}
        st.write_json(private/'report.json',report)
        with (stage/'ratings.csv').open('w',newline='',encoding='utf-8') as f:
            w=csv.DictWriter(f,fieldnames=FIELDS);w.writeheader();w.writerows({'clip':n} for n in sorted(key))
        (stage/'LISTEN.txt').write_text('Listen to blind/*.wav in randomized file order. Do not open private/ before rating.\n'
            'Rate 1 (low) to 5 (high): naturalness, violin identity, bow motion, preference separately.\n'
            'Use notes for timestamps, concrete defects and uncertainty. Save ratings.csv; run reveal.\n'
            'Synthetic fixture is plumbing evidence, not a violin listening experiment.\n',encoding='utf-8')
        verify(stage,manifest,recompute=False)
        stage.rename(out)
    return {'status':report['status'],'clips':len(key),'output':str(out),'perceptual_validation':'PENDING'}


def verify(out,manifest=None,recompute=False):
    private=out/'private';r=json.loads((private/'report.json').read_text());key=json.loads((private/'key.json').read_text());freeze=json.loads((private/'C-frozen.json').read_text())
    st.need(r['schema']=='ph9a-transfer-report-v1' and r['freeze']==freeze,'invalid report/freeze')
    for p,h in [('input-manifest.json',r['manifest_sha256']),('key.json',r['key_sha256']),('C-frozen.json',r['freeze_sha256']),('C.json',freeze['trajectory_sha256']),('C.wav',freeze['render_sha256']),('B.json',r['B_trajectory_sha256']),('B.wav',r['B_render_sha256'])]:
        st.need(digest(private/p)==h,'changed private artifact: '+p)
    expected=set('ABCD' if r['renderer']=='python_reference' else 'ABCDE')
    st.need(set(key.values())==expected and len(key)==len(expected) and set(key)==set(r['variants'])=={p.name for p in (out/'blind').glob('*.wav')},'wrong blind set')
    hashes=set()
    for name in key:
        d=r['variants'][name];p=out/'blind'/name;st.need(digest(p)==d['file_sha256'],'changed blind file')
        x=st.load_audio(p,r['frames']);actual=metrics(x)
        raw=private/(key[name]+'.wav');st.need(digest(raw)==d['raw_file_sha256'],'changed raw signal')
        samples=raw_read(raw,r['frames']);st.need(metrics(samples)==d['raw'],'raw metric mismatch')
        st.need(signal_hash([v*d['gain'] for v in samples])==actual['decoded_sha256'],'raw/listening correspondence mismatch')
        st.need(actual==d['listening'] and abs(actual['rms']-r['rms_target'])<2e-7 and actual['peak']<=.901,'invalid listening levels')
        st.need(actual['decoded_sha256'] not in hashes,'duplicate listening signal');hashes.add(actual['decoded_sha256'])
    st.need(r['target']['decoded_sha256'] not in {d['decoded_sha256'] for d in freeze['donors']},'target donor leak')
    st.need(r['target']['group'] not in {d['group'] for d in freeze['donors']},'target group leak')
    if manifest is not None:
        st.need(digest(manifest)==r['manifest_sha256'],'manifest changed');m,t,ds=load_inputs(manifest)
        st.need(digest(t['wav_path'])==r['target']['wav_sha256'] and digest(t['score_path'])==freeze['target_score_sha256'],'target changed')
        for d,p in zip(ds,freeze['donors']):
            st.need(d['id']==p['id'] and digest(d['wav_path'])==p['wav_sha256'] and digest(d['score_path'])==p['score_sha256'],'donor changed')
        if recompute:
            bank,_=donor_bank(ds,r['harmonics']);c,_=transfer(t['score_data'],bank,r['harmonics'])
            st.need(c==json.loads((private/'C.json').read_text()),'donor-only regeneration mismatch')
    return {'status':'PASS','evidence':r['evidence'],'renderer':r['renderer'],'clips':len(key),'perceptual_validation':'PENDING'}


def reveal(out):
    verify(out);key=json.loads((out/'private/key.json').read_text())
    with (out/'ratings.csv').open(newline='',encoding='utf-8') as f:rows=list(csv.DictReader(f))
    st.need(len(rows)==len(key) and {r['clip'] for r in rows}==set(key),'incomplete ratings')
    for r in rows:
        for field in FIELDS[1:5]:st.need(r[field] in ('1','2','3','4','5'),'rate all four fields before reveal')
    result={'status':'LISTENER_RATINGS_RECORDED','perceptual_validation':'ONE_LISTENER_EXPLORATORY',
            'ratings':[dict(r,variant=key[r['clip']],description=LABELS[key[r['clip']]]) for r in rows],
            'ratings_sha256':digest(out/'ratings.csv'),'no_automatic_naturalness_verdict':True}
    st.write_json(out/'revealed.json',result);return result


def fixture(out):
    out.mkdir(parents=True,exist_ok=False)
    def create(name,notes,seed):
        frames=notes[-1]['end']+st.HOP*2;score={'sample_rate':st.RATE,'frames':frames,'notes':notes};x=[0.]*frames
        for i,n in enumerate(notes):
            phase=0.;duration=n['end']-n['start']
            for j in range(duration):
                t=j/st.RATE;f=n['hz']*2**((18*math.sin(math.tau*(5+.2*seed)*t+.3*i))/1200);phase+=math.tau*f/st.RATE
                env=min(1.,j/800,(duration-1-j)/1000)
                x[n['start']+j]=env*sum(.14/h*(1+.3*math.sin(math.tau*(2+.1*h)*t+seed+h))*math.sin(h*phase+.2*h) for h in range(1,9))
        st.write_wav(out/(name+'.wav'),x);st.write_json(out/(name+'.score.json'),score)
        return {'id':name,'group':name+'-independent-synthetic','wav':name+'.wav','score':name+'.score.json'}
    def note(a,b,f):return {'start':round(a*st.RATE),'end':round(b*st.RATE),'hz':f}
    target=create('target',[note(.01,.27,293.665),note(.30,.57,440.),note(.57,.84,349.228)],1)
    donor=create('donor',[note(.01,.42,349.228),note(.47,.9,440.),note(.95,1.38,293.665)],3)
    st.write_json(out/'manifest.json',{'schema':'ph9a-transfer-v1','evidence':'synthetic','independent_donors_declared':True,'target':target,'donors':[donor]})
    return out/'manifest.json'


def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='cmd',required=True)
    a=sub.add_parser('fixture');a.add_argument('directory',type=Path)
    a=sub.add_parser('prepare');a.add_argument('manifest',type=Path);a.add_argument('output',type=Path);a.add_argument('--harmonics',type=int,default=26);a.add_argument('--reference-only',action='store_true');a.add_argument('--seed',type=int)
    a=sub.add_parser('verify');a.add_argument('output',type=Path);a.add_argument('--manifest',type=Path);a.add_argument('--recompute',action='store_true')
    a=sub.add_parser('reveal');a.add_argument('output',type=Path)
    a=p.parse_args()
    if a.cmd=='fixture':res={'manifest':str(fixture(a.directory)),'evidence':'synthetic'}
    elif a.cmd=='prepare':res=prepare(a.manifest,a.output,a.harmonics,a.reference_only,a.seed)
    elif a.cmd=='verify':
        st.need(not a.recompute or a.manifest is not None,'--recompute requires --manifest');res=verify(a.output,a.manifest,a.recompute)
    else:res=reveal(a.output)
    print(json.dumps(res,indent=2,allow_nan=False))

if __name__=='__main__':main()
