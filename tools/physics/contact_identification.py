#!/usr/bin/env python3
"""PH8 conditional contact-law discrimination, not autonomous bow simulation."""
import argparse
import json
import math
from pathlib import Path
from identification import (csv_rows, digest, finite, jacobian, norm2, read_json,
                            require, singular_values, write_json, SPLITS)

SCHEMA='ph8-contact-v1'


def load(path):
    data=read_json(path)
    require(data['schema']==SCHEMA and data['evidence'] in ('synthetic','measured'),'invalid contact schema')
    require(data['units']=={'normal':'N','tangential':'N','relative':'m/s'} and data['calibrated'] is True and data['synchronized'] is True,'calibrated synchronized contact channels required')
    for key in ('source','rights','calibration','geometry','environment','clock','mode_method'):
        require(isinstance(data[key],str) and data[key].strip(),'missing provenance: '+key)
    for key in ('sigma_mu','min_normal_N','min_slip_speed_m_s','stick_speed_tol_m_s','detached_force_tol_N','validation_wrms_limit','min_validation_improvement'):
        require(finite(data[key])>0,'invalid tolerance: '+key)
    lo,hi=map(finite,data['transition_bounds_m_s']);require(0<lo<hi and hi/lo<=1000,'invalid transition bounds')
    require(data['min_validation_improvement']<1,'invalid improvement fraction')
    groups={}; ids=set(); hashes=set()
    for trial in data['trials']:
        group,split=trial['group'],trial['split'];require(isinstance(group,str) and group and split in SPLITS,'invalid group/split')
        require(groups.setdefault(group,split)==split,'group leaks across split')
        require(trial['id'] not in ids and trial['clipped'] is False,'duplicate id or clipped trial');ids.add(trial['id'])
        raw=(path.parent/trial['path']).resolve();require(raw.is_relative_to(path.parent.resolve()),'trial path escapes dataset')
        checksum=digest(raw);require(checksum==trial['sha256'] and checksum not in hashes,'hash mismatch or duplicate trial');hashes.add(checksum)
    require(set(groups.values())==set(SPLITS),'all three splits required')
    return data


def samples(path,data,split):
    slip=[];stick=[];excluded=0;detached_violations=0;stick_speed_violations=0
    for trial in data['trials']:
        if trial['split']!=split:continue
        rows=csv_rows(path.parent/trial['path'],('time_s','mode','normal_N','force_N','relative_m_s'))
        require(all(b['time_s']>a['time_s'] for a,b in zip(rows,rows[1:])),'nonmonotonic trace time')
        for r in rows:
            n,f,v,mode=r['normal_N'],r['force_N'],r['relative_m_s'],r['mode'];require(n>=0 and mode in (0,1,2),'invalid contact mode/load')
            if mode==0:
                detached_violations+=int(abs(f)>data['detached_force_tol_N']);continue
            if n<data['min_normal_N']:
                excluded+=1;continue
            if mode==1:
                stick_speed_violations+=int(abs(v)>data['stick_speed_tol_m_s']);stick.append(abs(f)/n);continue
            if abs(v)<data['min_slip_speed_m_s']:
                excluded+=1;continue
            slip.append((abs(v),math.copysign(1.,v)*f/n))
    require(len(slip)>=8,'insufficient usable slip samples')
    return dict(slip=slip,stick=stick,excluded=excluded,detached_violations=detached_violations,stick_speed_violations=stick_speed_violations)


def mu(speed,params):
    ms,md,u=params
    return md if u is None else md+(ms-md)*max(0.,1-speed/u)


def metrics(batch,params,data):
    sigma=data['sigma_mu'];err=[(mu(v,params)-m)/sigma for v,m in batch['slip']]
    stick_violations=sum(x>params[0]+3*sigma for x in batch['stick'])
    return dict(wrms=math.sqrt(norm2(err)/len(err)),slip_count=len(err),stick_count=len(batch['stick']),excluded=batch['excluded'],stick_bound_violations=stick_violations,detached_violations=batch['detached_violations'],stick_speed_violations=batch['stick_speed_violations'])


def constrained_fit(points,u):
    # For fixed transition speed, fit mu_d + delta*z in 0<=md<=ms<=1.
    z=[max(0.,1-v/u) for v,m in points];y=[m for v,m in points];n=len(y)
    clip=lambda x:max(0.,min(1.,x))
    mz=sum(z)/n;my=sum(y)/n;var=sum((v-mz)**2 for v in z)
    candidates=[]
    if var>1e-15:
        d=sum((a-mz)*(b-my) for a,b in zip(z,y))/var;b=my-d*mz
        if b>=0 and d>=0 and b+d<=1:candidates.append((b,d))
    candidates.append((clip(my),0.))
    candidates.append((0.,clip(sum(a*b for a,b in zip(z,y))/max(1e-30,norm2(z)))))
    w=[1-v for v in z];b=clip(sum(a*(v-b) for a,v,b in zip(w,y,z))/max(1e-30,norm2(w)));candidates.append((b,1-b))
    b,d=min(candidates,key=lambda p:sum((p[0]+p[1]*a-b)**2 for a,b in zip(z,y)))
    params=[b+d,b,u];return dict(parameters=params,cost=sum((mu(v,params)-m)**2 for v,m in points))


def fit(path):
    data=load(path);train=samples(path,data,'train');val=samples(path,data,'validation');points=train['slip']
    lo,hi=data['transition_bounds_m_s'];a,b=math.log(lo),math.log(hi)
    profile=[constrained_fit(points,math.exp(a+(b-a)*i/100)) for i in range(101)]
    best=min(profile,key=lambda p:p['cost']);u=math.log(best['parameters'][2]);step=(b-a)/100
    for _ in range(5):
        candidates=[constrained_fit(points,math.exp(max(a,min(b,u+step*i/5)))) for i in range(-5,6)]
        best=min([best]+candidates,key=lambda p:p['cost']);u=math.log(best['parameters'][2]);step/=5
    p=best['parameters'];c=max(0.,min(1.,sum(m for v,m in points)/len(points)));cparams=[c,c,None]
    # Meaningful scaled coordinates: absolute coefficients and log transition speed.
    def residual(z):
        return [(mu(v,[z[0],z[1],math.exp(z[2])])-m)/data['sigma_mu'] for v,m in points]
    sv=singular_values(jacobian(residual,[p[0],p[1],u]));rank=sum(x>=max(1.,sv[0]*1e-7) for x in sv)
    coverage=any(v<p[2] for v,m in points) and any(v>p[2] for v,m in points)
    scores={name:{'parameters':params,'train':metrics(train,params,data),'validation':metrics(val,params,data)} for name,params in [('coulomb',cparams),('weakening',p)]}
    def passes(m):return m['wrms']<=data['validation_wrms_limit'] and all(m[key]==0 for key in ('stick_bound_violations','detached_violations','stick_speed_violations'))
    cv=scores['coulomb']['validation'];wv=scores['weakening']['validation']
    eligible=rank==3 and coverage and p[0]>p[1] and p[0]<1 and p[1]>0 and lo<p[2]<hi
    choose='weakening' if eligible and passes(wv) and wv['wrms']<cv['wrms']*(1-data['min_validation_improvement']) else ('coulomb' if passes(cv) else None)
    return dict(schema=SCHEMA,manifest_sha256=digest(path),evidence=data['evidence'],candidates=scores,weakening_rank=rank,weakening_singular_values=sv,transition_coverage=coverage,weakening_profile=profile,selected=choose,status='VALIDATION_PASS' if choose else 'REVIEW_REQUIRED',test_evaluated=False,physical_validation='NOT_ESTABLISHED',scope='conditional tangential force law only; no autonomous dynamics or causal attribution')


def evaluate(path,frozen):
    data=load(path);require(frozen['schema']==SCHEMA and frozen['manifest_sha256']==digest(path) and frozen['status']=='VALIDATION_PASS' and frozen['test_evaluated'] is False,'invalid frozen contact fit')
    name=frozen['selected'];require(name in ('coulomb','weakening'),'invalid model')
    p=frozen['candidates'][name]['parameters'];ms,md=map(finite,p[:2]);u=p[2];lo,hi=data['transition_bounds_m_s'];require(0<=md<=ms<=1 and ((name=='coulomb' and u is None and ms==md) or (name=='weakening' and u is not None and lo<=finite(u)<=hi)),'invalid parameters')
    result=metrics(samples(path,data,'test'),p,data);passed=result['wrms']<=data['validation_wrms_limit'] and all(result[key]==0 for key in ('stick_bound_violations','detached_violations','stick_speed_violations'))
    return dict(schema=SCHEMA,evidence=data['evidence'],manifest_sha256=digest(path),selected=name,parameters=p,test=result,status='PREDICTION_PASS' if passed else 'PREDICTION_FAIL',test_evaluated=True,physical_validation='NOT_ESTABLISHED')


def main():
    p=argparse.ArgumentParser(description=__doc__);sub=p.add_subparsers(dest='command',required=True)
    a=sub.add_parser('fit');a.add_argument('manifest',type=Path);a.add_argument('--output',type=Path,required=True)
    a=sub.add_parser('test');a.add_argument('manifest',type=Path);a.add_argument('frozen',type=Path);a.add_argument('--output',type=Path,required=True)
    args=p.parse_args();r=fit(args.manifest) if args.command=='fit' else evaluate(args.manifest,read_json(args.frozen))
    if args.command=='test':r['fit_sha256']=digest(args.frozen)
    write_json(args.output,r);print(json.dumps(r,indent=2,allow_nan=False))
    if r['status'] in ('REVIEW_REQUIRED','PREDICTION_FAIL'):raise SystemExit(1)


if __name__=='__main__':main()
