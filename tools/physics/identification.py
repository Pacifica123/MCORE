#!/usr/bin/env python3
"""PH8 offline measurement and inverse laboratory. Standard library only."""
from __future__ import annotations

import argparse
import cmath
import csv
import hashlib
import json
import math
import random
import statistics
import struct
from pathlib import Path

VERSION = 'ph8-v1'
SPLITS = ('train', 'validation', 'test')
BOUNDS = ((.001, .2), (.001, 2.), (1., 2000.))  # kg, N s/m, N/m


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read_json(path):
    return json.loads(path.read_text(encoding='utf-8'))


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, sort_keys=True, allow_nan=False)+'\n', encoding='utf-8')


def finite(x):
    x = float(x)
    require(math.isfinite(x), 'nonfinite sample')
    return x


def csv_rows(path, columns):
    with path.open(newline='', encoding='utf-8') as stream:
        reader = csv.DictReader(stream)
        require(reader.fieldnames is not None and len(set(reader.fieldnames)) == len(reader.fieldnames)
                and set(columns) <= set(reader.fieldnames), 'missing or duplicate CSV columns')
        rows = [{key: finite(row[key]) for key in columns} for row in reader]
    require(bool(rows), 'empty CSV')
    return rows


def load_dataset(path):
    """Validate immutable provenance and split boundaries before accessing values."""
    data = read_json(path)
    require(data['schema'] == VERSION, 'unsupported schema')
    require(data['evidence'] in ('synthetic', 'measured'), 'invalid evidence kind')
    require(data['units'] == {'input': 'N', 'output': 'm/s'}, 'requires force and velocity SI')
    require(data['calibrated'] is True and data['synchronized'] is True,
            'uncalibrated/asynchronous data are not physical FRF inputs')
    for key in ('source', 'rights', 'calibration', 'geometry', 'environment', 'clock'):
        require(isinstance(data[key], str) and data[key].strip(), 'missing provenance: '+key)
    require(data['protocol'] == 'periodic-steady-rectangular', 'unsupported measurement protocol')
    fs = finite(data['sample_rate_hz']); n = data['samples']
    require(fs > 0 and type(n) is int and 8 <= n <= 1_000_000, 'invalid sampling')
    floor = finite(data['frf_sigma_floor']); input_floor = finite(data['input_rms_floor_N'])
    require(floor > 0 and input_floor > 0, 'positive noise floors required')
    require(0 < finite(data['min_coherence']) <= 1, 'invalid coherence threshold')
    require(finite(data['validation_wrms_limit']) > 0, 'positive prediction tolerance required')
    seen, hashes, groups, counts, group_bins = set(), set(), {}, {}, {}
    for trial in data['trials']:
        ident, group, split = trial['id'], trial['group'], trial['split']
        require(isinstance(ident, str) and ident and ident not in seen, 'duplicate trial id')
        require(isinstance(group, str) and group and split in SPLITS, 'invalid group/split')
        require(groups.setdefault(group, split) == split, 'group leaks across split')
        require(trial['clipped'] is False, 'clipped or unknown saturation status')
        raw = (path.parent / trial['path']).resolve()
        require(raw.is_relative_to(path.parent.resolve()), 'trial path escapes dataset')
        checksum = digest(raw)
        require(checksum == trial['sha256'] and checksum not in hashes, 'hash mismatch or duplicate trial')
        bins = trial['bins']
        require(isinstance(bins, list) and bins and all(type(b) is int and 0 < b < n/2 for b in bins)
                and len(set(bins)) == len(bins), 'invalid DFT bins')
        require(group_bins.setdefault(group, tuple(bins)) == tuple(bins),
                'group must share DFT bins')
        key = (group, tuple(bins))
        counts[key] = counts.get(key, 0)+1
        seen.add(ident); hashes.add(checksum)
    require(set(groups.values()) == set(SPLITS), 'train, validation and test required')
    require(all(count >= 3 for count in counts.values()), 'at least 3 repeats per group/bin set')
    return data


def phasors(path, fs, n, bins):
    rows = csv_rows(path, ('time_s', 'force_N', 'velocity_m_s'))
    require(len(rows) == n, 'unexpected sample count')
    require(all(abs(r['time_s']-i/fs) <= 1e-7/fs for i,r in enumerate(rows)), 'nonuniform or shifted clock')
    result = {}
    for k in bins:
        basis = [cmath.exp(-2j*math.pi*k*i/n)*2/n for i in range(n)]
        result[k] = (sum(z*r['force_N'] for z,r in zip(basis,rows)),
                     sum(z*r['velocity_m_s'] for z,r in zip(basis,rows)))
    return result


def estimate_frf(pairs, floor, input_floor):
    """H1, coherence and delete-one jackknife covariance of Re/Im H1."""
    require(len(pairs) >= 3, 'at least three independent repeats')
    uu = [abs(u)**2 for u,y in pairs]; yu = [y*u.conjugate() for u,y in pairs]
    syy = sum(abs(y)**2 for u,y in pairs); suu = sum(uu); syu = sum(yu)
    if math.sqrt(suu/(2*len(pairs))) < input_floor or syy <= 0:
        return None
    h = syu/suu
    if any(suu-v <= 0 for v in uu):
        return None
    pseudo = [(syu-a)/(suu-b) for a,b in zip(yu,uu)]
    mean = sum(pseudo)/len(pseudo); scale = (len(pseudo)-1)/len(pseudo)
    d = [v-mean for v in pseudo]
    covariance = [scale*sum(v.real*v.real for v in d)+floor**2,
                  scale*sum(v.real*v.imag for v in d),
                  scale*sum(v.imag*v.imag for v in d)+floor**2]
    return h, min(1.,abs(syu)**2/(suu*syy)), covariance


def measure(path, split):
    data = load_dataset(path); groups = {}
    fs,n = data['sample_rate_hz'],data['samples']
    for trial in data['trials']:
        if trial['split'] != split:
            continue
        for k,pair in phasors(path.parent/trial['path'],fs,n,trial['bins']).items():
            groups.setdefault((trial['group'],k), []).append(pair)
    accepted, rejected = [], []
    for (group,k),pairs in sorted(groups.items()):
        row = {'group':group,'frequency_hz':k*fs/n,'repeats':len(pairs)}
        estimate = estimate_frf(pairs,data['frf_sigma_floor'],data['input_rms_floor_N'])
        if estimate is None:
            rejected.append(dict(row,reason='input null or absent output')); continue
        h,coh,cov = estimate
        row.update(re=h.real,im=h.imag,coherence=coh,covariance=cov)
        if coh < data['min_coherence']:
            rejected.append(dict(row,reason='low coherence')); continue
        accepted.append(row)
    return {'split':split,'accepted':accepted,'rejected':rejected,'evidence':data['evidence']}


def oscillator(f, theta):
    m,b,k = theta; w = math.tau*f
    return 1j*w/(k-m*w*w+1j*b*w)


def residual(rows, theta):
    out=[]
    for row in rows:
        delta=oscillator(row['frequency_hz'],theta)-complex(row['re'],row['im'])
        a,c,b=row['covariance']; l=math.sqrt(a); j=c/l; d=math.sqrt(b-j*j)
        x=delta.real/l
        out.extend((x,(delta.imag-j*x)/d))
    return out


def norm2(x): return sum(v*v for v in x)


def jacobian(func,x,h=1e-5):
    columns=[]
    for j in range(len(x)):
        lo=x.copy(); hi=x.copy(); lo[j]-=h; hi[j]+=h
        columns.append([(a-b)/(2*h) for a,b in zip(func(hi),func(lo))])
    return columns


def qr_solve(columns, rhs):
    """Reorthogonalized modified Gram-Schmidt for small, damped LS."""
    q=[]; n=len(columns); r=[[0.]*n for _ in range(n)]
    for j,col in enumerate(columns):
        v=col.copy()
        for _ in range(2):
            for i,u in enumerate(q):
                z=sum(a*b for a,b in zip(u,v)); r[i][j]+=z
                v=[a-z*b for a,b in zip(v,u)]
        r[j][j]=math.sqrt(norm2(v)); require(r[j][j]>1e-14,'rank-deficient QR')
        q.append([a/r[j][j] for a in v])
    y=[sum(a*b for a,b in zip(u,rhs)) for u in q]; x=[0.]*n
    for i in range(n-1,-1,-1):
        x[i]=(y[i]-sum(r[i][j]*x[j] for j in range(i+1,n)))/r[i][i]
    return x


def singular_values(columns):
    """Small one-sided Jacobi SVD; avoid squaring condition number."""
    a=[c.copy() for c in columns]
    for _ in range(40):
        changed=False
        for i in range(len(a)):
            for j in range(i+1,len(a)):
                aa,bb=norm2(a[i]),norm2(a[j]); ab=sum(x*y for x,y in zip(a[i],a[j]))
                if not aa or not bb or abs(ab)<=1e-13*math.sqrt(aa*bb):continue
                angle=.5*math.atan2(2*ab,aa-bb); c,s=math.cos(angle),math.sin(angle)
                a[i],a[j]=([c*x+s*y for x,y in zip(a[i],a[j])],[-s*x+c*y for x,y in zip(a[i],a[j])]);changed=True
        if not changed:break
    return sorted((math.sqrt(norm2(c)) for c in a),reverse=True)


def optimize(rows, start, fixed=None):
    fixed=fixed or {}; free=[j for j in range(3) if j not in fixed]
    bounds=[tuple(map(math.log,BOUNDS[j])) for j in free]
    x=[math.log(start[j]) for j in free]; damping=.01; evaluations=0
    def theta(z):
        vals=dict(fixed); vals.update({j:math.exp(v) for j,v in zip(free,z)})
        return [min(BOUNDS[j][1],max(BOUNDS[j][0],vals[j])) for j in range(3)]
    def fun(z):
        nonlocal evaluations
        evaluations+=1;return residual(rows,theta(z))
    r=fun(x); cost=norm2(r); status='budget'
    for _ in range(150):
        j=jacobian(fun,x); n=len(x)
        cols=[c+[math.sqrt(damping)*float(i==k) for k in range(n)] for i,c in enumerate(j)]
        dx=qr_solve(cols,[-v for v in r]+[0.]*n)
        z=[max(lo,min(hi,v+d)) for v,d,(lo,hi) in zip(x,dx,bounds)]
        trial=fun(z); new=norm2(trial)
        if new < cost:
            improvement=cost-new;x,r,cost=z,trial,new;damping=max(1e-12,damping/3)
            if improvement <= 1e-10*max(1.,cost):status='converged';break
        else:
            damping=min(1e16,damping*10)
            if norm2(dx)<1e-18:status='stationary';break
    return {'parameters':theta(x),'cost':cost,'status':status,'evaluations':evaluations}


def prediction(rows, theta):
    require(bool(rows),'no accepted FRF bins')
    errors=[oscillator(r['frequency_hz'],theta)-complex(r['re'],r['im']) for r in rows]
    return {'wrms':math.sqrt(norm2(residual(rows,theta))/(2*len(rows))),
            'complex_rmse_m_s_per_N':math.sqrt(sum(abs(e)**2 for e in errors)/len(rows)),
            'residuals':[{'group':r['group'],'frequency_hz':r['frequency_hz'],
                          're':e.real,'im':e.imag} for r,e in zip(rows,errors)]}


def fit(path):
    data=load_dataset(path); train=measure(path,'train'); val=measure(path,'validation')
    rows=train['accepted']; require(len(rows)>=4 and len({r['frequency_hz'] for r in rows})>=4,'insufficient independent frequency bins')
    rng=random.Random(481); starts=[[.02,.04,20.]]+[[math.exp(rng.uniform(math.log(lo),math.log(hi))) for lo,hi in BOUNDS] for _ in range(9)]
    runs=[optimize(rows,x) for x in starts]; best=min(runs,key=lambda v:v['cost']); theta=best['parameters']
    j=jacobian(lambda z:residual(rows,list(map(math.exp,z))),list(map(math.log,theta)))
    sv=singular_values(j); fine=singular_values(jacobian(lambda z:residual(rows,list(map(math.exp,z))),list(map(math.log,theta)),1e-6))
    rank=sum(s>=max(1.,sv[0]*1e-7) for s in sv)
    # Profile cost, not confidence intervals: diagonal/jackknife covariance ignores cross-bin correlation.
    lo,hi=BOUNDS[0]; grid=sorted(set([lo,hi,theta[0]]+[max(lo,min(hi,theta[0]*a)) for a in (.5,.8,.95,1.05,1.2,2.)]))
    profile=[optimize(rows,theta,{0:m}) for m in grid]
    validation=prediction(val['accepted'],theta)
    validation_pass=(rank==3 and not train['rejected'] and not val['rejected'] and
                     best['status']!='budget' and validation['wrms']<=data['validation_wrms_limit'])
    return {'schema':VERSION,'model':'single_passive_oscillator_admittance','manifest_sha256':digest(path),
            'evidence':data['evidence'],'parameter_units':['kg','N s/m','N/m'],'bounds':BOUNDS,
            'parameters':theta,'multistart':runs,'singular_values_log_parameters':sv,'singular_values_finer_fd':fine,
            'local_rank':rank,'rank_rule':'singular value >= max(1, 1e-7*smax) in whitened log coordinates; heuristic',
            'mass_profile':profile,'train':prediction(rows,theta),'validation':validation,
            'rejected':train['rejected']+val['rejected'],'validation_pass':validation_pass,
            'test_evaluated':False,'status':'VALIDATION_PASS' if validation_pass else 'REVIEW_REQUIRED',
            'physical_validation':'NOT_ESTABLISHED'}


def evaluate(path, frozen):
    data=load_dataset(path)
    require(frozen['schema']==VERSION and frozen['model']=='single_passive_oscillator_admittance' and frozen['manifest_sha256']==digest(path), 'frozen fit does not match dataset')
    require(frozen['validation_pass'] is True and frozen['test_evaluated'] is False, 'fit not eligible for final test')
    theta=[finite(x) for x in frozen['parameters']];require(len(theta)==3 and all(lo<=x<=hi for x,(lo,hi) in zip(theta,BOUNDS)),'invalid frozen parameters')
    test=measure(path,'test'); metrics=prediction(test['accepted'],theta)
    return {'schema':VERSION,'evidence':data['evidence'],'manifest_sha256':digest(path),'parameters':theta,'test':metrics,
            'rejected':test['rejected'],'test_evaluated':True,
            'status':'PREDICTION_PASS' if not test['rejected'] and metrics['wrms']<=data['validation_wrms_limit'] else 'PREDICTION_FAIL',
            'physical_validation':'NOT_ESTABLISHED'}


def bow_metrics(path, f0, min_episode_s):
    require(math.isfinite(f0) and math.isfinite(min_episode_s) and f0>0 and min_episode_s>=0,'invalid analysis parameters')
    rows=csv_rows(path,('time_s','mode','normal_N','force_N','relative_m_s','bridge_N'))
    require(len(rows)>=3,'short bow trace'); dt=rows[1]['time_s']-rows[0]['time_s'];require(dt>0,'invalid dt')
    require(all(abs(r['time_s']-rows[0]['time_s']-i*dt)<1e-6*dt and r['mode'] in (0,1,2) and r['normal_N']>=0 for i,r in enumerate(rows)),'invalid bow trace')
    episodes=[]; start=0
    for i in range(1,len(rows)+1):
        if i==len(rows) or rows[i]['mode']!=rows[start]['mode']:
            episodes.append({'mode':int(rows[start]['mode']),'start_s':rows[start]['time_s'],'duration_s':(i-start)*dt});start=i
    slips=[e for e in episodes if e['mode']==2]; kept=[e for e in slips if e['duration_s']>=min_episode_s]
    periods=[(b['start_s']-a['start_s'])*f0 for a,b in zip(kept,kept[1:])]
    bridge=[r['bridge_N'] for r in rows]; late=bridge[3*len(bridge)//4:]; mean=statistics.mean(late)
    return {'source_sha256':digest(path),'evidence':'simulation_trace_or_unverified_import','dt_s':dt,'reference_f0_hz':f0,
            'min_episode_s':min_episode_s,'raw_slips':len(slips),'retained_slips':len(kept),
            'slip_intervals_in_reference_periods':periods,'stick_fraction':sum(r['mode']==1 for r in rows)/len(rows),
            'bridge_late_ac_rms_N':math.sqrt(statistics.mean((x-mean)**2 for x in late)),
            'episodes':episodes,'helmholtz_qualification':'NOT_ESTABLISHED'}


def read_wav(path, channel):
    """RIFF PCM16/24/32 or IEEE float32, no resampling or gain changes."""
    with path.open('rb') as stream:
        head=stream.read(12);require(len(head)==12 and head[:4]==b'RIFF' and head[8:]==b'WAVE','requires little-endian RIFF WAVE')
        end=8+struct.unpack_from('<I',head,4)[0];require(end<=path.stat().st_size,'truncated RIFF')
        fmt=raw=None
        while stream.tell()+8<=end:
            key,size=struct.unpack('<4sI',stream.read(8));require(stream.tell()+size+(size%2)<=end,'truncated chunk')
            if key==b'fmt ':
                require(fmt is None and 16<=size<=4096,'invalid fmt chunk');fmt=stream.read(size)
            elif key==b'data':
                require(raw is None,'multiple data chunks unsupported');raw=stream.read(size)
            else:stream.seek(size,1)
            if size%2:stream.seek(1,1)
    require(fmt is not None and raw is not None,'missing WAV chunks')
    tag,ch,fs,rate,align,bits=struct.unpack_from('<HHIIHH',fmt)
    require((tag==1 and bits in (16,24,32)) or (tag==3 and bits==32),'requires PCM16/24/32 or IEEE float32 (non-extensible RIFF)')
    width=bits//8;require(ch>0 and fs>0 and 0<=channel<ch and align==ch*width and rate==fs*align and len(raw)%align==0 and raw,'invalid WAV format')
    scale=2**(bits-1);x=[]
    for offset in range(channel*width,len(raw),align):
        x.append(finite(struct.unpack_from('<f',raw,offset)[0]) if tag==3 else int.from_bytes(raw[offset:offset+width],'little',signed=True)/scale)
    full=sum(abs(v)>=1 if tag==3 else v in (-1.,1.-1/scale) for v in x)
    return fs,x,full,'float32' if tag==3 else f'pcm{bits}'


def fft(x):
    n=len(x);a=[complex(v) for v in x];j=0
    for i in range(1,n):
        bit=n//2
        while j&bit:j^=bit;bit//=2
        j^=bit
        if i<j:a[i],a[j]=a[j],a[i]
    size=2
    while size<=n:
        step=cmath.exp(-2j*math.pi/size)
        for i in range(0,n,size):
            w=1+0j
            for j in range(i,i+size//2):
                u,v=a[j],w*a[j+size//2];a[j],a[j+size//2]=u+v,u-v;w*=step
        size*=2
    return a


def spectrum_features(x,fs):
    if len(x)<16:return None
    n=min(1024,2**(len(x).bit_length()-1));hop=n//2
    window=[.5-.5*math.cos(math.tau*i/n) for i in range(n)];power=[0.]*(n//2+1);frames=0
    for start in range(0,len(x)-n+1,hop):
        values=fft([x[start+i]*window[i] for i in range(n)])
        for k in range(len(power)):power[k]+=abs(values[k])**2*(1 if k in (0,n//2) else 2)
        frames+=1
    total=sum(power)
    return dict(fft_samples=n,hop_samples=hop,frames=frames,bin_hz=fs/n,centroid_hz=sum(k*fs/n*v for k,v in enumerate(power))/total if total else None,
                above_2000_hz_power_fraction=sum(v for k,v in enumerate(power) if k*fs/n>=2000)/total if total and fs/2>=2000 else None)


def audio_metrics(path, channel, windows):
    fs,x,full,encoding=read_wav(path,channel);n=len(x)
    features=[]
    for a,b in windows:
        require(0<=a<b<=n/fs,'window out of range'); part=x[round(a*fs):round(b*fs)];require(bool(part),'empty window')
        rms=math.sqrt(statistics.mean(v*v for v in part));peak=max(map(abs,part))
        features.append({'start_s':a,'end_s':b,'rms_fs':rms,'peak_fs':peak,'crest_factor':peak/rms if rms else None,'spectrum':spectrum_features(part,fs)})
    return {'evidence':'audio_only','source_sha256':digest(path),'channel':channel,'sample_rate_hz':fs,'duration_s':n/fs,'encoding':encoding,
            'full_scale_or_over_samples':full,'windows':features,'physical_identification':'NOT_ELIGIBLE'}


def main():
    p=argparse.ArgumentParser(description=__doc__); sub=p.add_subparsers(dest='command',required=True)
    a=sub.add_parser('frf');a.add_argument('manifest',type=Path);a.add_argument('--split',choices=('train','validation'),required=True)
    a=sub.add_parser('fit');a.add_argument('manifest',type=Path);a.add_argument('--output',type=Path,required=True)
    a=sub.add_parser('test');a.add_argument('manifest',type=Path);a.add_argument('frozen',type=Path);a.add_argument('--output',type=Path,required=True)
    a=sub.add_parser('bow');a.add_argument('trace',type=Path);a.add_argument('--f0',type=float,required=True);a.add_argument('--min-episode-us',type=float,required=True)
    a=sub.add_parser('audio');a.add_argument('wav',type=Path);a.add_argument('--channel',type=int,default=0);a.add_argument('--window',nargs=2,type=float,action='append',required=True)
    args=p.parse_args()
    if args.command=='frf': result=measure(args.manifest,args.split)
    elif args.command=='fit':result=fit(args.manifest);write_json(args.output,result)
    elif args.command=='test':result=evaluate(args.manifest,read_json(args.frozen));result['fit_sha256']=digest(args.frozen);write_json(args.output,result)
    elif args.command=='bow':result=bow_metrics(args.trace,args.f0,args.min_episode_us*1e-6)
    else:result=audio_metrics(args.wav,args.channel,args.window)
    print(json.dumps(result,indent=2,allow_nan=False))
    if result.get('status') in ('REVIEW_REQUIRED','PREDICTION_FAIL'):raise SystemExit(1)


if __name__=='__main__':main()
