#!/usr/bin/env python3
"""PH9-B1 regression: synthetic only, native spectral comparison by default."""
import argparse
import csv
import json
import math
import tempfile
from pathlib import Path
import spectral_trajectory as st
import transfer_performance as tp
import transfer_qualification as tq
from check_spectral import rejects


def main():
    p=argparse.ArgumentParser();p.add_argument('--oracle-self-test',action='store_true');a=p.parse_args()
    with tempfile.TemporaryDirectory(prefix='ph9b1-check-') as tmp:
        root=Path(tmp); manifest=tp.fixture(root/'inputs');out=root/'run'
        result=tq.prepare(manifest,out,reference_only=a.oracle_self_test,seed=17)
        audit=tq.verify(out,manifest,recompute=True)
        private=out/'private';t={k:json.loads((private/(k+'.json')).read_text()) for k in ('N1','N2','N3','N4','N5','N6','P1')}
        assert t['N1']['frames']==t['N2']['frames']==t['N3']['frames']
        assert t['N4']['frames']==t['N5']['frames']==t['N6']['frames']==round(t['N1']['frames']*tq.TIME_RATIO)
        for x,y in zip(t['N2']['knots'],t['N3']['knots']):
            assert x[0]==y[0] and x[2:]==y[2:] and abs(1200*math.log2(y[1]/x[1])-tq.PITCH_CENTS)<1e-10
        for x,y in zip(t['N4']['knots'],t['N5']['knots']):
            assert x[0]==y[0] and x[2:]==y[2:] and abs(1200*math.log2(y[1]/x[1])-tq.PITCH_CENTS)<1e-10
        for x,y in zip(t['N4']['knots'],t['N6']['knots']):
            assert x[0]==y[0] and x[2:]==y[2:]
            assert y[1]==st.sample_rows(t['N1']['knots'],y[0]+(t['N1']['frames']-t['N6']['frames'])/2)[0]
        assert any(x[1]!=y[1] for x,y in zip(t['N4']['knots'],t['N6']['knots']))
        native_error=None
        if not a.oracle_self_test:
            native_error=max(max(abs(u-v) for u,v in zip(tp.raw_read(private/(k+'.wav'),v['frames']),st.python_render(v))) for k,v in t.items())
            assert native_error<2e-6,native_error
        # No access to target waveform is required for build; invalid contents cannot affect it.
        m,target,_=tp.load_inputs(manifest);target['wav_path'].write_bytes(b'not a wav')
        assert tq.verify(out,manifest,recompute=True)['status']=='PASS'
        rejects(lambda:tq.reveal(out));key=json.loads((private/'key.json').read_text())
        with (out/'ratings.csv').open('w',newline='',encoding='utf-8') as f:
            w=csv.DictWriter(f,fieldnames=tq.FIELDS);w.writeheader();w.writerows(dict(clip=k,**{field:'3' for field in tq.FIELDS[1:5]},notes='тест') for k in sorted(key))
        assert tq.reveal(out)['status']=='LISTENER_RATINGS_RECORDED'
        assert 'тест' in (out/'revealed.json').read_text()
        file=out/'blind'/next(iter(key));data=file.read_bytes();file.write_bytes(data[:-4]+b'\0\0\0\0'+b'X');rejects(lambda:tq.verify(out));file.write_bytes(data)
        # Silence padding does not qualify as active material.
        rejects(lambda:tq.loop_group({'x':[0.]*48000}))
        assert tq.active_frames([.1]*480+[0.]*48000)==480
        print(json.dumps({'status':'PASS','evidence':'synthetic only','native_max_abs_error':native_error,'groups':result['groups'],'audit':audit,'negative_controls':['invalid target WAV invariant','unrated reveal','corrupt WAV','silent material'],'perceptual_validation':'NOT_TESTED'},indent=2))


if __name__=='__main__':main()
