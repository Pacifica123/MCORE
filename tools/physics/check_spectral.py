#!/usr/bin/env python3
"""PH9-A synthetic qualification; default also requires native Rust and PH7."""
import argparse
import csv
import json
import math
import subprocess
import tempfile
from pathlib import Path
import spectral_trajectory as st
import transfer_performance as tp
from identification import digest


def rejects(fn):
    try:fn()
    except (ValueError, AssertionError):return
    raise AssertionError('negative control accepted')


def simple(frames,rows):
    return st.validate({'schema':st.SCHEMA,'sample_rate':st.RATE,'frames':frames,'harmonics':len(rows[0])-2,'knots':rows})


def compare_native(t,p):
    st.render(t,p);native=tp.raw_read(p,t['frames']);ref=st.python_render(t)
    error=max(abs(x-y) for x,y in zip(native,ref));assert error<2e-6,error
    return error


def main():
    p=argparse.ArgumentParser();p.add_argument('--oracle-self-test',action='store_true');a=p.parse_args()
    report={'status':'PASS','evidence':'synthetic only','native':not a.oracle_self_test}
    with tempfile.TemporaryDirectory(prefix='ph9a-check-') as tmp:
        root=Path(tmp);n=4800;f=400.
        t=simple(n,[[0,f,.3],[n-1,f,.3]])
        x=st.python_render(t);err=max(abs(v-.3*math.sin(math.tau*f*i/st.RATE)) for i,v in enumerate(x));assert err<1e-11;report['analytic_sine_error']=err
        chirp=simple(n,[[0,200.,.2],[n-1,500.,.2]])
        x=st.python_render(chirp);err=max(abs(v-.2*math.sin(math.tau/st.RATE*(200*i+150*i*i/(n-1)))) for i,v in enumerate(x));assert err<1e-11;report['analytic_chirp_error']=err
        # Adding a redundant control knot must not restart phase.
        mid=1777;split=simple(n,[[0,200.,.2],[mid,200+300*mid/(n-1),.2],[n-1,500.,.2]])
        assert max(abs(u-v) for u,v in zip(x,st.python_render(split)))<1e-11
        alias=simple(n,[[0,12000.,0.,.9],[n-1,12000.,0.,.9]])
        assert not any(st.python_render(alias))
        rejects(lambda: simple(n,[[0,f,.3],[0,f,.3],[n-1,f,.3]]))
        rejects(lambda: simple(n,[[0,f,-.3],[n-1,f,.3]]))
        rejects(lambda: simple(n,[[0,float('nan'),.3],[n-1,f,.3]]))
        # Known stationary signal: independent exact harmonics and non-grid fundamental.
        n=st.RATE//4;f=331.7;amps=[.2,.09,.05,.025];phase=[.1,.7,1.4,2.]
        score={'sample_rate':st.RATE,'frames':n,'notes':[{'start':0,'end':n,'hz':330.}]}
        sig=[sum(v*math.sin(math.tau*f*(h+1)*i/st.RATE+phase[h]) for h,v in enumerate(amps)) for i in range(n)]
        est=st.analyze(sig,score,8);inner=[r for r in est['knots'] if 2048<=r[0]<n-2048]
        cents=max(abs(1200*math.log2(r[1]/f)) for r in inner)
        amplitude=max(abs(r[2+h]-v)/v for r in inner for h,v in enumerate(amps))
        assert cents<5 and amplitude<.08,(cents,amplitude)
        report.update(pitch_max_error_cents=cents,harmonic_max_relative_amplitude_error=amplitude)
        modified=st.modify(est,score,4,True,True);assert modified['harmonics']==4
        assert all(r[1]==330 for r in modified['knots'])
        for old,new in zip(est['knots'],modified['knots']):
            assert abs(sum(a*a for a in old[2:6])-sum(a*a for a in new[2:]))<1e-12
        # Arbitrary microtonal target and duration change: donor relative cents
        # must be preserved, with no target recording or equal-tempered quantization.
        target_hz=330*2**(37/1200)
        micro_score={'sample_rate':st.RATE,'frames':2400,'notes':[{'start':0,'end':2400,'hz':target_hz}]}
        donor_note={'start':0,'end':4800,'hz':330.}
        donor=[{'id':'synthetic','note_index':0,'note':donor_note,'rows':[[0,333.,.2],[4799,333.,.2]]}]
        micro,_=tp.transfer(micro_score,donor,1)
        relative_error=max(abs(1200*math.log2(r[1]/target_hz)-1200*math.log2(333/330)) for r in micro['knots'])
        assert relative_error<1e-10
        report['microtonal_transfer_relative_cents_error']=relative_error
        if not a.oracle_self_test:
            report['native_max_abs_error']=max(compare_native(v,root/(str(i)+'.wav')) for i,v in enumerate([t,chirp,split,alias,est,modified]))
            bad=root/'invalid.tsv';bad.write_text('0\t400\t-1\n15\t400\t1\n')
            p=subprocess.run(['cargo','run','--release','--locked','-q','-p','mcore-physics','--bin','spectral-lab','--','48000','16',str(bad),str(root/'invalid.wav')],cwd=st.ROOT,capture_output=True)
            assert p.returncode!=0 and not (root/'invalid.wav').exists()
        manifest=tp.fixture(root/'inputs');out=root/'run'
        tp.prepare(manifest,out,reference_only=a.oracle_self_test,seed=7)
        report['transfer']=tp.verify(out,manifest,recompute=True)
        key=json.loads((out/'private/key.json').read_text());r=json.loads((out/'private/report.json').read_text())
        report['listening_rms_max_error']=max(abs(v['listening']['rms']-r['rms_target']) for v in r['variants'].values())
        # Native spectral rendering of full B/C must agree with the reference.
        if not a.oracle_self_test:
            for k in 'BC':
                traj=json.loads((out/f'private/{k}.json').read_text());x=tp.raw_read(out/f'private/{k}.wav',traj['frames']);y=st.python_render(traj)
                assert max(abs(u-v) for u,v in zip(x,y))<2e-6
        rejects(lambda:tp.reveal(out))
        with (out/'ratings.csv').open('w',newline='') as fcsv:
            w=csv.DictWriter(fcsv,fieldnames=tp.FIELDS);w.writeheader();w.writerows(dict(clip=k,**{field:'3' for field in tp.FIELDS[1:5]}) for k in sorted(key))
        assert tp.reveal(out)['status']=='LISTENER_RATINGS_RECORDED'
        # Corruption must fail verification; restore afterwards.
        path=out/'blind'/next(iter(key));data=path.read_bytes();path.write_bytes(data[:-4]+b'\0\0\0\0'+b'X');rejects(lambda:tp.verify(out));path.write_bytes(data)
        # Replace target sound while keeping the score. C must not change at all.
        m,tar,ds=tp.load_inputs(manifest);target=tar['wav_path'];original=target.read_bytes()
        target_x=st.load_audio(target,tar['score_data']['frames']);st.write_wav(target,[v*(.35+.25*math.sin(i/5000)) for i,v in enumerate(target_x)])
        rejects(lambda:tp.verify(out,manifest))
        second=root/'changed-target';tp.prepare(manifest,second,reference_only=True,seed=7)
        assert digest(second/'private/C.json')==digest(out/'private/C.json')
        # The renderer differs in native mode; compare reference C to the same trajectory, not WAV headers.
        if a.oracle_self_test:assert digest(second/'private/C.wav')==digest(out/'private/C.wav')
        assert digest(second/'private/B.wav')!=digest(out/'private/B.wav') or not a.oracle_self_test
        target.write_bytes(original)
        # Same recording bytes under different names/groups are not accepted.
        m['target']['wav']='target.wav';m['donors'][0]['wav']='copy.wav';m['donors'][0]['score']='target.score.json'
        (manifest.parent/'copy.wav').write_bytes(original);st.write_json(manifest,m)
        rejects(lambda:tp.prepare(manifest,root/'leaked',reference_only=True))
        assert not (root/'leaked').exists()
        report['negative_controls']=['invalid knots','above Nyquist','unrated reveal','corrupt listening file','changed source','duplicate target/donor']
        report['target_audio_independence']='C trajectory invariant to replacing target audio'
        report['physical_validation']='NOT_ESTABLISHED';report['perceptual_validation']='NOT_TESTED'
    print(json.dumps(report,indent=2,allow_nan=False))

if __name__=='__main__':main()
