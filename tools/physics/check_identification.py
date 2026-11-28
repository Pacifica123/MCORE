#!/usr/bin/env python3
"""PH8 qualification: independent synthetic measurements, negative controls, native export bridge."""
import argparse
import cmath
import copy
import csv
import io
import json
import math
import random
import statistics
import subprocess
import tempfile
import wave
import struct
from pathlib import Path
import identification as lab
import contact_identification as contact

ROOT=Path(__file__).resolve().parents[2]
TRUTH=(.026,.085,29.)
FS=256; N=256


def check(ok, message):
    if not ok: raise AssertionError(message)


def reject(fn, phrase):
    try:fn()
    except (ValueError,AssertionError) as exc:
        check(phrase in str(exc),str(exc))
    else:raise AssertionError('negative control accepted: '+phrase)


def forward(f,theta):
    # Independent impedance form; complex velocity/force, exp(+i omega t).
    m,b,k=theta; w=2*math.pi*f
    return 1/complex(b,w*m-k/w)


def generate(directory, wrong=False, native=None):
    directory.mkdir(parents=True,exist_ok=True)
    rng=random.Random(889 if wrong else 482)
    data=dict(schema=lab.VERSION,evidence='synthetic',units={'input':'N','output':'m/s'},
              calibrated=True,synchronized=True,source='PH8 independent analytic impedance fixture' if native is None else 'PH2 native modal FRF exported to synthetic periodic records',
              rights='MCORE generated synthetic data',calibration='exact unit scale; additive output noise',geometry='single colocated force/velocity port',environment='synthetic; no room',clock='exact common clock',protocol='periodic-steady-rectangular',sample_rate_hz=FS,samples=N,
              frf_sigma_floor=.006,input_rms_floor_N=.0001,min_coherence=.97,validation_wrms_limit=3.,trials=[])
    splits={'train':[2,4,5,6,8,10,12], 'validation':[3,7,9,14,26], 'test':[2,5,8,11,22,30]}
    for split,bins in splits.items():
        for repeat in range(5):
            u=[.04*cmath.exp(1j*rng.uniform(-math.pi,math.pi)) for _ in bins]
            h=[native[f] if native is not None else forward(f,TRUTH) for f in bins]
            if wrong:
                # A weak, high-Q extra mode, nearly invisible on low-band training data.
                h=[v+.008*forward(f,(.012,.0005,.012*(math.tau*26)**2)) for f,v in zip(bins,h)]
            y=[a*b for a,b in zip(u,h)]
            name=f'{split}-{repeat}.csv'; path=directory/name
            with path.open('w',newline='',encoding='utf-8') as out:
                writer=csv.writer(out);writer.writerow(['time_s','force_N','velocity_m_s'])
                for i in range(N):
                    e=[cmath.exp(1j*math.tau*f*i/FS) for f in bins]
                    writer.writerow([i/FS,sum((a*b).real for a,b in zip(u,e)),sum((a*b).real for a,b in zip(y,e))+rng.gauss(0,.00005)])
            data['trials'].append(dict(id=f'{split}-{repeat}',group=split+'-session',split=split,path=name,sha256=lab.digest(path),bins=bins,clipped=False))
    path=directory/'dataset.json';lab.write_json(path,data);return path


def ambiguity():
    # The free response with fixed IC depends only on b/m and k/m.
    def decay(z):
        m,b,k=map(math.exp,z); gamma=b/(2*m); wd=math.sqrt(k/m-gamma*gamma)
        return [math.exp(-gamma*t)*(math.cos(wd*t)+gamma/wd*math.sin(wd*t)) for t in [i*.005 for i in range(200)]]
    z=list(map(math.log,TRUTH));a=decay(z);b=decay([v+math.log(2) for v in z]);diff=max(abs(x-y) for x,y in zip(a,b));check(diff<1e-12,'free-scale invariance')
    sv=lab.singular_values(lab.jacobian(decay,z));check(sv[2]<sv[0]*1e-7,'free response rank')
    # Unknown observation gain creates the same forced-FRF scaling ambiguity.
    gain_error=max(abs(forward(f,TRUTH)-2*forward(f,[2*x for x in TRUTH])) for f in (2,5,9,20));check(gain_error<1e-12,'unknown gain invariance')
    return dict(free_scale_error=diff,free_singular_values=sv,unknown_gain_scale_error=gain_error)


def reversal():
    x=[math.exp(-i/12)*math.sin(.8*i) for i in range(64)];y=x[::-1]
    def dft(s):return [abs(sum(v*cmath.exp(-2j*math.pi*k*i/len(s)) for i,v in enumerate(s))) for k in range(len(s))]
    e=max(abs(a-b) for a,b in zip(dft(x),dft(y)));t=math.sqrt(sum((a-b)**2 for a,b in zip(x,y)))
    check(e<1e-10 and t>1,'time reversal counterexample');return dict(magnitude_max_error=e,time_domain_l2=t)


def contact_fixture(directory,variant):
    directory.mkdir(parents=True,exist_ok=True);rng=random.Random(805)
    data=dict(schema=contact.SCHEMA,evidence='synthetic',units={'normal':'N','tangential':'N','relative':'m/s'},calibrated=True,synchronized=True,source='independent synthetic controlled contact sweep',rights='MCORE generated synthetic data',calibration='known SI; coefficient noise',geometry='single tangential contact',environment='synthetic',clock='common clock',mode_method='prescribed synthetic contact labels',sigma_mu=.003,min_normal_N=.05,min_slip_speed_m_s=.005,stick_speed_tol_m_s=.001,detached_force_tol_N=.001,validation_wrms_limit=3.,min_validation_improvement=.25,transition_bounds_m_s=[.03,.8],trials=[])
    for j,split in enumerate(lab.SPLITS):
        for rep in range(3):
            path=directory/f'{split}-{rep}.csv'
            with path.open('w',newline='') as out:
                w=csv.writer(out);w.writerow(['time_s','mode','normal_N','force_N','relative_m_s'])
                w.writerow([0,0,0,0,0]);w.writerow([.001,1,.4,.06,0])
                for i in range(90):
                    speed=(.45+.3*rng.random()) if variant=='plateau' else .015+.59*rng.random()
                    normal=.15+.5*rng.random();sgn=(-1)**i
                    coeff=.16 if variant=='coulomb' else (.32-.16*min(speed/.27,1.))
                    if variant=='history' and split!='train':coeff+=.08 if rep%2 else -.07
                    w.writerow([.002+i*.001,2,normal,sgn*normal*(coeff+rng.gauss(0,.001)),sgn*speed])
            data['trials'].append(dict(id=f'{split}-{rep}',group=split+'-contact-session',split=split,path=path.name,sha256=lab.digest(path),clipped=False))
    path=directory/'dataset.json';lab.write_json(path,data);return path


def contact_checks(directory):
    path=contact_fixture(directory/'weakening','weakening');f=contact.fit(path);check(f['selected']=='weakening' and f['weakening_rank']==3,'weakening identification')
    t=contact.evaluate(path,f);p=f['candidates']['weakening']['parameters'];error=max(abs(a/b-1) for a,b in zip(p,(.32,.16,.27)));check(error<.02 and t['status']=='PREDICTION_PASS','contact parameter recovery')
    c=contact.fit(contact_fixture(directory/'coulomb','coulomb'));check(c['selected']=='coulomb','Coulomb control selection')
    plateau=contact.fit(contact_fixture(directory/'plateau','plateau'));check(plateau['selected']!='weakening','plateau cannot identify weakening')
    history=contact.fit(contact_fixture(directory/'history','history'));check(history['selected'] is None,'unmodeled contact change must reject both laws')
    lab.write_json(directory/'weakening'/'frozen.json',f)
    return dict(weakening_parameters=p,max_relative_parameter_error=error,weakening_test_wrms=t['test']['wrms'],coulomb_selected=c['selected'],plateau_selected=plateau['selected'],plateau_rank=plateau['weakening_rank'],history_status=history['status'])


def native_checks(directory):
    response={}
    for f in (2,3,4,5,6,7,8,9,10,11,12,14,22,26,30):
        cmd=['cargo','run','--locked','--release','-q','-p','mcore-physics','--bin','mechanics-lab','--','frf-modal',str(f)]
        rows=list(csv.DictReader(io.StringIO(subprocess.run(cmd,cwd=ROOT,check=True,capture_output=True,text=True).stdout)))
        row=next(r for r in rows if r['input']=='0' and r['output']=='0');response[f]=complex(float(row['re']),float(row['im']))
    p=generate(directory/'native',native=response); result=lab.fit(p); test=lab.evaluate(p,result)
    expected=(.02,2*.02*math.tau*4*.03,.02*(math.tau*4)**2)
    error=max(abs(a/b-1) for a,b in zip(result['parameters'],expected));check(error<.03 and test['status']=='PREDICTION_PASS','native modal identification')
    cmd=['cargo','run','--locked','--release','-q','-p','mcore-physics','--bin','bow-lab','--','rigid','32',str(.5/(440*32)),'3400','.3','.15','.3','.01','220','repeat']
    path=directory/'native-bow.csv';path.write_text(subprocess.run(cmd,cwd=ROOT,check=True,capture_output=True,text=True).stdout)
    features=lab.bow_metrics(path,220.,50e-6);check(features['raw_slips']>0 and features['bridge_late_ac_rms_N']>0 and any(e['mode']==0 for e in features['episodes']),'native bow trace import')
    return dict(modal_relative_error=error,modal_test_wrms=test['test']['wrms'],bow_raw_slips=features['raw_slips'],bow_retained_slips=features['retained_slips'])


def run(directory, native=False):
    path=generate(directory/'good');frozen=lab.fit(path);check(frozen['validation_pass'],'valid fit rejected');test=lab.evaluate(path,frozen)
    err=max(abs(a/b-1) for a,b in zip(frozen['parameters'],TRUTH));check(err<.015 and frozen['local_rank']==3 and test['status']=='PREDICTION_PASS','known parameter recovery')
    check(not frozen['test_evaluated'],'test leakage flag');check(max(abs(a/b-1) for a,b in zip(frozen['singular_values_log_parameters'],frozen['singular_values_finer_fd']))<1e-4,'finite difference sensitivity')
    # Holdout changed with train and validation fixed. Fit must not use test values.
    raw=lab.read_json(path);changed=copy.deepcopy(raw)
    t=next(t for t in changed['trials'] if t['split']=='test');p=path.parent/t['path'];original=p.read_bytes();lines=original.decode().splitlines();parts=lines[2].split(',');parts[-1]=str(float(parts[-1])+0.5);lines[2]=','.join(parts);p.write_text('\n'.join(lines)+'\n');t['sha256']=lab.digest(p);lab.write_json(path,changed)
    altered=lab.fit(path);check(altered['parameters']==frozen['parameters'],'test leakage');reject(lambda:lab.evaluate(path,frozen),'does not match dataset');p.write_bytes(original);lab.write_json(path,raw)
    bad=copy.deepcopy(raw);bad['trials'][0]['group']='test-session';lab.write_json(path,bad);reject(lambda:lab.load_dataset(path),'group leaks')
    bad=copy.deepcopy(raw);bad['trials'][0]['clipped']=True;lab.write_json(path,bad);reject(lambda:lab.load_dataset(path),'clipped')
    bad=copy.deepcopy(raw);bad['calibrated']=False;lab.write_json(path,bad);reject(lambda:lab.load_dataset(path),'uncalibrated')
    bad=copy.deepcopy(raw);bad['trials'][0]['sha256']='0'*64;lab.write_json(path,bad);reject(lambda:lab.load_dataset(path),'hash mismatch')
    lab.write_json(path,raw)
    check(lab.estimate_frf([(0j,1j)]*3,.01,.001) is None,'null input accepted')
    incoherent=lab.estimate_frf([(1+0j,y) for y in (1j,-1j,1+0j,-1+0j)],.01,.001);check(incoherent[1]<1e-12,'coherence not detected')
    wrong=lab.fit(generate(directory/'wrong',wrong=True));check(wrong['train']['wrms']<3 and not wrong['validation_pass'] and wrong['validation']['wrms']>10,'wrong structure not discriminated')
    # Audio features and short contact-switch discrimination: synthetic, not physical measurement.
    wav=directory/'audio.wav'
    with wave.open(str(wav),'wb') as out:
        out.setnchannels(1);out.setsampwidth(2);out.setframerate(1000);out.writeframes(struct.pack('<1000h',*([8192]*500+[4096]*500)))
    audio=lab.audio_metrics(wav,0,[(0,.5),(.5,1)]);check([r['rms_fs'] for r in audio['windows']]==[.25,.125] and audio['physical_identification']=='NOT_ELIGIBLE','audio-only scale')
    floatwav=directory/'float.wav';payload=struct.pack('<32f',*([.5]*31+[1.25]));fmt=struct.pack('<HHIIHH',3,1,8000,32000,4,32);body=b'WAVE'+b'fmt '+struct.pack('<I',len(fmt))+fmt+b'data'+struct.pack('<I',len(payload))+payload;floatwav.write_bytes(b'RIFF'+struct.pack('<I',len(body))+body)
    fa=lab.audio_metrics(floatwav,0,[(0,.004)]);check(fa['encoding']=='float32' and fa['full_scale_or_over_samples']==1 and fa['windows'][0]['peak_fs']==1.25,'float WAV raw scale')
    spectrum=lab.spectrum_features([math.sin(math.tau*128*i/1024) for i in range(1024)],1024);check(abs(spectrum['centroid_hz']-128)<1e-8,'spectral centroid')
    bow=directory/'bow.csv'
    with bow.open('w',newline='') as out:
        writer=csv.writer(out);writer.writerow(['time_s','mode','normal_N','force_N','relative_m_s','bridge_N'])
        for i,mode in enumerate([0,1,2,1,2,2,2,1,0]):writer.writerow([i*.0001,mode,.4 if mode else 0.,.1,0.,math.sin(i)])
    features=lab.bow_metrics(bow,220.,.0002);check(features['raw_slips']==2 and features['retained_slips']==1 and features['helmholtz_qualification']=='NOT_ESTABLISHED','episode discrimination')
    result=dict(status='PASS',evidence='synthetic qualification only',recovered=frozen['parameters'],truth=TRUTH,max_relative_parameter_error=err,
                local_rank=frozen['local_rank'],singular_values=frozen['singular_values_log_parameters'],train_wrms=frozen['train']['wrms'],validation_wrms=frozen['validation']['wrms'],test_wrms=test['test']['wrms'],wrong_model_train_wrms=wrong['train']['wrms'],wrong_model_validation_wrms=wrong['validation']['wrms'],ambiguity=ambiguity(),time_reversal=reversal(),negative_controls=['cross-split group','clipping','uncalibrated','hash mismatch','changed frozen manifest','input null','zero coherence','wrong structure'],contact=contact_checks(directory/'contact'),native=native_checks(directory) if native else None)
    if not native:lab.write_json(directory/'good'/'frozen.json',frozen);lab.write_json(directory/'good'/'test.json',test)
    return result


def main():
    p=argparse.ArgumentParser();p.add_argument('--oracle-self-test',action='store_true',help='Python qualification only; skip required default native bridge');p.add_argument('--keep-fixture',type=Path);a=p.parse_args()
    if a.keep_fixture:
        check(not a.keep_fixture.exists(),'fixture directory must not exist');a.keep_fixture.mkdir(parents=True);r=run(a.keep_fixture,not a.oracle_self_test)
    else:
        with tempfile.TemporaryDirectory(prefix='mcore-ph8-') as tmp:r=run(Path(tmp),not a.oracle_self_test)
    print(json.dumps(r,indent=2,allow_nan=False))

if __name__=='__main__':main()
