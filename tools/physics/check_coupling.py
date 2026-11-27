#!/usr/bin/env python3
"""PH4: independent dense monolithic oracle; default compares actual Rust traces.
Python self-test only qualifies the harness. No physical measurements claimed.
"""
from __future__ import annotations
import argparse
import csv
import hashlib
import io
import json
import math
import platform
import subprocess
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
L, MU, T, S0, S1 = .65, .004, 20., 1.3, .002
BM = [.012, .018]
BW = [1., -.6]
OMEGA = [2*math.pi*82, 2*math.pi*137]
BK = [m*w*w for m,w in zip(BM,OMEGA)]
BC = [2*m*w*z for m,w,z in zip(BM,OMEGA,[.015,.025])]


def dot(a,b):
    return math.fsum(x*y for x,y in zip(a,b))


def mv(a,x):
    return [dot(row,x) for row in a]


def inverse(a):
    n = len(a)
    aug = [list(row)+[float(i==j) for j in range(n)] for i,row in enumerate(a)]
    for i in range(n):
        p = max(range(i,n),key=lambda j:abs(aug[j][i]))
        assert abs(aug[p][i])>1e-20
        aug[i],aug[p]=aug[p],aug[i]
        pivot=aug[i][i]
        aug[i]=[x/pivot for x in aug[i]]
        for j in range(n):
            if i!=j:
                factor=aug[j][i]
                aug[j]=[x-factor*y for x,y in zip(aug[j],aug[i])]
    return [row[n:] for row in aug]


@dataclass(frozen=True)
class Case:
    kind: str = 'flex'
    n: int = 16
    dt: float = .0001
    steps: int = 1000
    k: float = 350.
    c: float = .06
    r: float = .08
    drive: str = 'both'

    def args(self):
        return [str(x) for x in (self.kind,self.n,self.dt,self.steps,self.k,self.c,self.r,self.drive)]

    def force(self,i):
        t=max(i-1,0)*self.dt
        fs=0. if self.drive=='body' else .015*math.sin(2*math.pi*63*t)
        fb=0. if self.drive=='string' else (.015*math.sin(2*math.pi*63*t) if self.drive=='body' else .025*math.sin(2*math.pi*91*t))
        return fs,fb


class Reference:
    def __init__(self,c):
        self.c=c
        self.n=c.n if c.kind=='flex' else c.n-1 # only active nodes 1..n
        self.h=L/c.n
        self.m=[MU*self.h*(.5 if i==c.n else 1.) for i in range(1,self.n+1)]
        self.a=[[0.]*self.n for _ in range(self.n)]
        for i,row in enumerate(self.a):
            row[i]=2/self.h**2
            if i>0: row[i-1]=(-2. if i+1==c.n else -1.)/self.h**2
            if i+1<self.n: row[i+1]=-1/self.h**2
        self.ei=.0005 if c.kind=='stiff' else 0.
        self.b=self.weights(1. if c.kind=='flex' else .783)
        self.g=self.weights(.313 if c.drive=='both' else 1. if c.kind=='flex' else .783)
        self.z=c.c+.5*c.dt*c.k
        # Unknowns all string centered velocities, two body midpoint velocities,
        # and link force. Solve a single independent linear system, not scalar
        # mobility elimination used by Rust. Force and velocity weights match.
        n=self.n; dt=c.dt
        matrix=[[0.]*(n+3) for _ in range(n+3)]
        for i in range(n):
            for j in range(n):
                matrix[i][j]=(1+dt*S0 if i==j else 0.)+dt*S1*self.a[i][j]
            matrix[i][-1]=dt*self.b[i]/(2*self.m[i])
        for i in range(2):
            for j in range(2):
                matrix[n+i][n+j]=(BM[i]+dt/2*BC[i]+dt*dt/4*BK[i] if i==j else 0.)+dt/2*c.r*BW[i]*BW[j]
            matrix[n+i][-1]=-dt/2*BW[i]
        matrix[-1]=[-self.z*x for x in self.b]+[self.z*x for x in BW]+[1.]
        self.inv=inverse(matrix)
        # Independent transcription of the production Schur reduction. Use
        # only in self-test to distinguish the two numerical organizations.
        self.si=inverse([row[:n] for row in matrix[:n]])
        self.bi=[1/(BM[i]+dt/2*BC[i]+dt*dt/4*BK[i]) for i in range(2)]
        self.sy=mv(self.si,[dt*w/(2*m) for w,m in zip(self.b,self.m)])
        self.by=[a*dt/2*w for a,w in zip(self.bi,BW)]


    def weights(self,position):
        x=position*self.c.n
        return [max(0.,1.-abs(x-i)) for i in range(1,self.n+1)]

    def accel(self,q):
        aq=mv(self.a,q)
        return [T/MU*x+self.ei/MU*y for x,y in zip(aq,mv(self.a,aq))]

    def full(self,q):
        return [0.]+q+([0.] if self.c.kind=='stiff' else [])

    def gap(self,q,p,bq):
        return .5*dot(self.b,[x+y for x,y in zip(q,p)])-dot(BW,bq)

    def energy(self,q,p,bq,bv):
        dt=self.c.dt
        # Independent energy from mass-weighted discrete operator, includes
        # bending and cross-layer potential, not instantaneous elastic energy.
        kinetic=.5*dot(self.m,[((x-y)/dt)**2 for x,y in zip(q,p)])
        potential=.5*dot([m*x for m,x in zip(self.m,q)],self.accel(p))
        body=.5*(dot(BM,[x*x for x in bv])+dot(BK,[x*x for x in bq]))
        link=.5*self.c.k*self.gap(q,p,bq)**2
        return kinetic+potential+body+link,link

    def make_row(self,i,q,p,bq,bv,extra):
        e,link=self.energy(q,p,bq,bv)
        row={'step':i,'time_s':i*self.c.dt,'energy_J':e,'link_energy_J':link,
             'bq0_m':bq[0],'bq1_m':bq[1],'bv0_m_s':bv[0],'bv1_m_s':bv[1]}
        row.update(extra)
        for j,(x,y) in enumerate(zip(self.full(q),self.full(p))):
            row[f'q{j}_m']=x;row[f'prev{j}_m']=y
        return row

    def scalar_solve(self,rhs):
        n=self.n;c=self.c
        sf=mv(self.si,rhs[:n]);bf=[a*b for a,b in zip(self.bi,rhs[n:n+2])]
        ys=dot(self.b,self.sy);yb=dot(BW,self.by)
        load=1+yb*c.r
        f=(rhs[-1]+self.z*(dot(self.b,sf)-dot(BW,bf)/load))/(1+self.z*(ys+yb/load))
        vb=(dot(BW,bf)+yb*f)/load
        return [x-y*f for x,y in zip(sf,self.sy)]+[x+y*(f-c.r*vb) for x,y in zip(bf,self.by)]+[f]

    def trajectory(self,scalar=False):
        c=self.c; dt=c.dt;n=self.n
        q=p=[0.]*n;bq=bv=[0.]*2
        names=['external_string_N','external_body_N','link_force_N','vs_m_s','vb_m_s','work_J','loss_J','residual_J','string_work_J','body_work_J','link_loss_J','radiation_loss_J','interface_residual_J']
        rows=[self.make_row(0,q,p,bq,bv,dict.fromkeys(names,0.))]
        for i in range(1,c.steps+1):
            fs,fb=c.force(i)
            rhs=[(x-y)/dt+dt/2*(fs*w/m-a) for x,y,w,m,a in zip(q,p,self.g,self.m,self.accel(q))]
            rhs += [m*v+dt/2*(fb*w-k*x) for m,v,w,k,x in zip(BM,bv,BW,BK,bq)]
            rhs += [c.k*self.gap(q,p,bq)]
            x=self.scalar_solve(rhs) if scalar else mv(self.inv,rhs);sv=x[:n];mid=x[n:n+2];f=x[-1]
            vs=dot(self.b,sv);vb=dot(BW,mid)
            q1=[a+2*dt*v for a,v in zip(p,sv)];bq1=[a+dt*v for a,v in zip(bq,mid)];bv1=[2*v-a for a,v in zip(bv,mid)]
            e0,l0=self.energy(q,p,bq,bv);e1,l1=self.energy(q1,q,bq1,bv1)
            ws=dt*(fs*dot(self.g,sv)-f*vs);wb=dt*(fb*vb+f*vb-c.r*vb*vb)
            linkloss=dt*c.c*(vs-vb)**2;radloss=dt*c.r*vb*vb
            stringloss=2*dt*(S0*dot(self.m,[v*v for v in sv])+S1*dot([m*v for m,v in zip(self.m,sv)],mv(self.a,sv)))
            loss=stringloss+dt*dot(BC,[v*v for v in mid])+linkloss+radloss
            work=dt*(fs*dot(self.g,sv)+fb*vb)
            interface=l1-l0+dt*f*(vb-vs)+linkloss
            vals=[fs,fb,f,vs,vb,work,loss,e1-e0-work+loss,ws,wb,linkloss,radloss,interface]
            rows.append(self.make_row(i,q1,q,bq1,bv1,dict(zip(names,vals))))
            p,q,bq,bv=q,q1,bq1,bv1
        return rows

    def audit(self,rows,expected):
        c=self.c;n=self.n;dt=c.dt
        assert len(rows)==len(expected)
        max_error=0.; max_interface=0.; cumulative=0.; scale=0.
        for i,(row,ref) in enumerate(zip(rows,expected)):
            assert set(row)==set(ref), (set(row)^set(ref))
            for key,x in ref.items():
                y=row[key]
                assert math.isfinite(y),(i,key,y)
                # Absolute floor accommodates roundoff in signed near-zero work.
                tol=2e-9*max(abs(x),abs(y))+2e-12
                assert abs(x-y)<=tol,(c,i,key,x,y,tol)
                max_error=max(max_error,abs(x-y))
            if not i: continue
            prev=rows[i-1]
            q=[row[f'q{j}_m'] for j in range(1,n+1)]
            p=[row[f'prev{j}_m'] for j in range(1,n+1)]
            old=[prev[f'prev{j}_m'] for j in range(1,n+1)]
            assert all(abs(p[j-1]-prev[f'q{j}_m'])<1e-14 for j in range(1,n+1))
            sv=[(x-y)/(2*dt) for x,y in zip(q,old)]
            bq=[row[f'bq{j}_m'] for j in range(2)];bv=[row[f'bv{j}_m_s'] for j in range(2)]
            mid=[.5*(row[f'bv{j}_m_s']+prev[f'bv{j}_m_s']) for j in range(2)]
            vs=dot(self.b,sv);vb=dot(BW,mid);f=row['link_force_N']
            work=dt*(row['external_string_N']*dot(self.g,sv)+row['external_body_N']*vb)
            loss=2*dt*(S0*dot(self.m,[x*x for x in sv])+S1*dot([m*x for m,x in zip(self.m,sv)],mv(self.a,sv)))+dt*dot(BC,[x*x for x in mid])+dt*c.c*(vs-vb)**2+dt*c.r*vb**2
            energy,link=self.energy(q,p,bq,bv)
            defect=energy-prev['energy_J']-work+loss
            interface=link-prev['link_energy_J']+dt*f*(vb-vs)+dt*c.c*(vs-vb)**2
            assert abs(row['work_J']-work)<2e-12 and abs(row['loss_J']-loss)<2e-12
            assert abs(row['energy_J']-energy)<2e-12 and abs(row['interface_residual_J']-interface)<2e-12
            assert loss>=-1e-20
            scale+=abs(work)+loss; cumulative+=abs(defect); max_interface=max(max_interface,abs(interface))
        assert cumulative<=1e-8*max(scale,1e-20),(cumulative,scale)
        return {'case':c.args(),'max_field_error':max_error,'relative_accumulated_absolute_energy_defect':cumulative/max(scale,1e-20),'max_interface_defect_J':max_interface,'peak_string_velocity':max(abs(r['vs_m_s']) for r in rows),'peak_body_velocity':max(abs(r['vb_m_s']) for r in rows),'radiation_J':sum(r['radiation_loss_J'] for r in rows)}


def native(args):
    result=subprocess.run(['cargo','run','--locked','-q','-p','mcore-physics','--bin','coupling-lab','--',*args],cwd=ROOT,capture_output=True,text=True,timeout=120,check=True)
    return [{k:float(v) for k,v in r.items()} for r in csv.DictReader(io.StringIO(result.stdout))]


def radiation_reference(r,dt):
    # Closed-form discrete derivative of sine, linearly interpolated after delay.
    a=2*math.pi*120*dt
    gain=1.2/(4*math.pi*r)*2e-5*math.sin(a/2)/dt
    delay=r/(340*dt)
    def at(i): return 0. if i<0 else gain*math.cos(a*(i+.5))
    out=[]
    for i in range(500):
        t=i-delay;j=math.floor(t);frac=t-j
        out.append({'time_s':(i+.5)*dt,'pressure_Pa':(1-frac)*at(j)+frac*at(j+1)})
    return out


def radiation_transcription(r, dt):
    flow = [1e-5*math.sin(2*math.pi*120*i*dt) for i in range(501)]
    d = [1.2/(4*math.pi*r*dt)*(b-a) for a,b in zip(flow,flow[1:])]
    out=[]
    for i in range(len(d)):
        t=i-r/(340*dt); j=math.floor(t); a=t-j
        sample=lambda k: d[k] if 0<=k<len(d) else 0.
        out.append({'time_s':(i+.5)*dt,'pressure_Pa':(1-a)*sample(j)+a*sample(j+1)})
    return out


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--oracle-self-test',action='store_true');args=parser.parse_args()
    cases=[Case(),Case('stiff',24,.00008,1250),Case(k=0,c=0,r=0,drive='body'),Case(k=0,c=0,r=0,drive='string'),Case(drive='body'),Case(drive='string'),Case(r=0,drive='body'),Case(c=0,r=0),Case(k=0,c=.12),Case(k=1200,c=.15,r=.3)]
    results=[];traces=[]
    for c in cases:
        ref=Reference(c);exp=ref.trajectory();rows=ref.trajectory(scalar=True) if args.oracle_self_test else native(c.args());results.append(ref.audit(rows,exp));traces.append(rows)
    assert results[2]['peak_string_velocity']==0 and results[3]['peak_body_velocity']==0
    assert results[4]['peak_string_velocity']>1e-5 and results[5]['peak_body_velocity']>1e-5
    reciprocal=max(abs(a['vs_m_s']-b['vb_m_s']) for a,b in zip(traces[4],traces[5]))
    assert reciprocal<2e-10,reciprocal
    assert results[4]['radiation_J']>0 and results[6]['radiation_J']==0
    load_effect=max(abs(a['vs_m_s']-b['vs_m_s']) for a,b in zip(traces[4],traces[6]))
    assert load_effect>1e-6
    # A bad interface report must not pass, even if trajectory is correct.
    corrupted=[dict(row) for row in traces[0]];corrupted[25]['interface_residual_J']+=1e-5
    try: Reference(cases[0]).audit(corrupted,Reference(cases[0]).trajectory())
    except AssertionError: pass
    else: raise AssertionError('corrupted interface accepted')
    rad=[]
    for radius in [.34,.68,.51]:
        exp=radiation_reference(radius,.0001)
        rows=radiation_transcription(radius,.0001) if args.oracle_self_test else native(['radiation',str(radius),'0.0001'])
        assert len(rows)==500
        err=max(abs(a['pressure_Pa']-b['pressure_Pa']) for a,b in zip(rows,exp));assert err<1e-11
        assert all(abs(a['time_s']-b['time_s'])<1e-14 for a,b in zip(rows,exp));rad.append(rows)
    dist=max(abs(2*rad[1][i]['pressure_Pa']-rad[0][i-10]['pressure_Pa']) for i in range(21,500));assert dist<1e-11
    if not args.oracle_self_test:
        assert native(cases[0].args())==traces[0]
        for bad in [['flex','16','0.0001','10','-1','0','0','both'],['flex','16','0.01','10','10','0','0','both'],['radiation','0','0.0001']]:
            try: native(bad)
            except subprocess.CalledProcessError: pass
            else: raise AssertionError(('invalid case accepted',bad))
    print(json.dumps({'status':'PASS','mode':'oracle-self-test' if args.oracle_self_test else 'native','platform':platform.platform(),'cases':results,'reciprocity_max_m_s':reciprocal,'radiation_backreaction_max_m_s':load_effect,'radiation_distance_delay_error_Pa':dist,'radiation_cases':3,'corruption_rejected':True,'checker_sha256':hashlib.sha256(Path(__file__).read_bytes()).hexdigest()},indent=2))


if __name__=='__main__':main()
