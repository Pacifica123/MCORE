#!/usr/bin/env python3
"""PH3 synthetic qualification. Stdlib only. Native is the default; oracle is not native evidence."""
from __future__ import annotations

import argparse
import cmath
import csv
import hashlib
import io
import json
import math
from pathlib import Path
import platform
import subprocess
from dataclasses import dataclass

ROOT = Path(__file__).resolve().parents[2]
L, MU = 0.65, 0.004


@dataclass(frozen=True)
class Case:
    kind: str
    n: int
    dt: float
    steps: int
    mode: int = 1
    amp: float = 0.001
    force: float = 0.0
    pos: float = 0.313
    drive: float = 0.0

    def args(self):
        return [str(x) for x in (self.kind, self.n, self.dt, self.steps, self.mode,
                                 self.amp, self.force, self.pos, self.drive)]

    def parameters(self):
        ei = 0.0005 if self.kind in ('stiff', 'bar', 'damped', 'micro', 'pluck') else 0.0
        t = 0.0 if self.kind == 'bar' else 20.0
        if self.kind == 'micro':
            t = MU * (2 * L * 55 * 2**(3/19))**2 - ei * (math.pi/L)**2
        s0 = 1.3 if self.kind in ('damped', 'pluck') else 0.5 if self.kind == 'free' else 0.0
        s1 = 0.002 if self.kind in ('damped', 'pluck', 'free', 'mixed') else 0.0
        return t, ei, s0, s1

    def pinned(self, i):
        return (i == 0 and self.kind != 'free') or (i == self.n and self.kind not in ('free', 'mixed'))

    def shape(self):
        def at(i):
            x = i/self.n
            if self.pinned(i):
                return 0.0
            if self.kind == 'free':
                return self.amp*math.cos(self.mode*math.pi*x)
            if self.kind == 'mixed':
                return self.amp*math.sin((self.mode+0.5)*math.pi*x)
            if self.kind == 'pulse':
                z=(x-0.3)/0.12
                return self.amp*math.cos(math.pi*z/2)**4 if abs(z)<1 else 0.0
            if self.kind == 'pluck':
                return self.amp*(x/self.pos if x <= self.pos else (1-x)/(1-self.pos))
            return self.amp*math.sin(self.mode*math.pi*x)
        return [at(i) for i in range(self.n+1)]

    def force_at(self, k):
        return self.force*math.cos(2*math.pi*self.drive*k*self.dt)

    def weights(self):
        z = self.pos*self.n
        i = min(int(z), self.n-1)
        return [(i, 1-(z-i)), (i+1, z-i)]

    def sample(self, q):
        return sum(q[i]*w for i,w in self.weights())

    def masses(self):
        return [MU*L/self.n*(0.5 if i in (0,self.n) else 1) for i in range(self.n+1)]

    def nodal(self, f):
        result = [0.0]*(self.n+1)
        for i,w in self.weights():
            if not self.pinned(i):
                result[i] = w*f
        return result


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def edges(q):
    return [b-a for a,b in zip(q,q[1:])]


def lap(c, q):
    # Assemble edge fluxes and divide by cell widths (independent of Rust stencil).
    d = edges(q)
    flux = [-d[0]] + [a-b for a,b in zip(d,d[1:])] + [d[-1]]
    return [0.0 if c.pinned(i) else f*MU/(m*(L/c.n))
            for i,(f,m) in enumerate(zip(flux,c.masses()))]


def energy(c,a,b):
    t,ei,_,_ = c.parameters()
    h = L/c.n
    e = sum(m*((x-y)/c.dt)**2/2 for m,x,y in zip(c.masses(),a,b))
    e += t/(2*h)*sum(x*y for x,y in zip(edges(a),edges(b)))
    if ei:
        e += ei*h/2*sum(x*y for x,y in zip(lap(c,a),lap(c,b)))
    return e


def initial_previous(c):
    q = c.shape()
    t,ei,_,_ = c.parameters()
    a = lap(c,q)
    aa = lap(c,a)
    return [x+c.dt**2/2*(f/m-t/MU*y-ei/MU*z)
            for x,f,m,y,z in zip(q,c.nodal(c.force_at(0)),c.masses(),a,aa)]


def oracle(c):
    """Self-test only: solve directly for the next displacement, not centered velocity."""
    n,dt,h = c.n,c.dt,L/c.n
    t,ei,s0,s1 = c.parameters()
    r = dt*s1/h**2
    lower,upper,diag = [0.]*(n+1),[0.]*(n+1),[1.]*(n+1)
    for i in range(n+1):
        if c.pinned(i):
            continue
        diag[i] += dt*s0+2*r
        if i>0 and not c.pinned(i-1):
            lower[i] = -r*(2 if i==n else 1)
        if i<n and not c.pinned(i+1):
            upper[i] = -r*(2 if i==0 else 1)
    for i in range(1,n+1):
        lower[i] /= diag[i-1]
        diag[i] -= lower[i]*upper[i-1]
    q,prev = c.shape(),initial_previous(c)
    rows = []
    for j in range(c.steps+1):
        f = c.force_at(max(0,j-1))
        e = energy(c,q,prev)
        w=d=res=0.
        if j:
            u = [(a-b)/(2*dt) for a,b in zip(q,older)]
            w = dt*f*c.sample(u)
            d = 2*dt*(s0*sum(m*x*x for m,x in zip(c.masses(),u)) + MU*s1/h*sum(x*x for x in edges(u)))
            res = e-energy(c,prev,older)-w+d
        rows.append((j,j*dt,f,c.sample(q),c.sample([(a-b)/dt for a,b in zip(q,prev)]),e,w,d,0.,res,q,prev))
        if j == c.steps:
            break
        a,ap = lap(c,q),lap(c,prev)
        aa = lap(c,a)
        next_q = [2*x-(1-dt*s0)*y+dt*s1*z+dt**2*(f/m-t/MU*p-ei/MU*b)
                  for x,y,z,f,m,p,b in zip(q,prev,ap,c.nodal(c.force_at(j)),c.masses(),a,aa)]
        for i in range(1,n+1):
            next_q[i] -= lower[i]*next_q[i-1]
        next_q[n] /= diag[n]
        for i in range(n-1,-1,-1):
            next_q[i] = (next_q[i]-upper[i]*next_q[i+1])/diag[i]
        older,prev,q = prev,q,next_q
    return rows


def native(c):
    result = subprocess.run(['cargo','run','--locked','-q','-p','mcore-physics','--bin','string-lab','--',*c.args()],
                            cwd=ROOT, capture_output=True, text=True, check=True, timeout=120)
    reader = csv.reader(io.StringIO(result.stdout))
    header = next(reader)
    require(header[:10] == ['step','time_s','force_N','pickup_m','pickup_half_v_m_s','energy_J','work_J','loss_J','param_work_J','residual_J'], 'CSV schema')
    require(header[10:] == [x for i in range(c.n+1) for x in (f'q{i}_m',f'prev{i}_m')], 'CSV grid schema')
    rows = []
    for line in reader:
        vals = list(map(float,line))
        require(len(vals)==10+2*(c.n+1) and all(map(math.isfinite,vals)), 'nonfinite/shape')
        rows.append((*vals[:10], vals[10::2],vals[11::2]))
    return rows


def verify(c, rows):
    require(len(rows)==c.steps+1,'trace length')
    dt,h = c.dt,L/c.n
    t,ei,s0,s1 = c.parameters()
    masses=c.masses()
    total_w=total_d=abs_w=max_res=0.
    last_q,last_prev=None,None
    for j,row in enumerate(rows):
        k,time,f,pickup,half_v,e,w,d,param,res,q,prev = row
        require(k==j and abs(time-j*dt)<1e-12 and abs(f-c.force_at(max(0,j-1)))<1e-12,'time/force')
        require(all(math.isfinite(x) for x in (*q,*prev,e,w,d,res,pickup,half_v)), 'finite trace')
        require(all(q[i]==prev[i]==0 for i in range(c.n+1) if c.pinned(i)), 'boundary')
        require(abs(pickup-c.sample(q))<1e-12 and abs(half_v-c.sample([(a-b)/dt for a,b in zip(q,prev)]))<1e-9,'pickup')
        require(abs(e-energy(c,q,prev))<1e-11*max(abs(e),1e-12)+1e-17 and e>=0 and d>=0 and param==0,'energy storage')
        if j==0:
            require(max(abs(a-b) for a,b in zip(q,c.shape()))<1e-14,'initial q')
            require(max(abs(a-b) for a,b in zip(prev,initial_previous(c)))<1e-14,'Taylor initial layer')
            require(w==d==res==0,'initial ledger')
        else:
            require(prev==last_q,'state continuity')
            v=[(a-b)/(2*dt) for a,b in zip(q,last_prev)]
            ww=dt*f*c.sample(v)
            dd=2*dt*(s0*sum(m*x*x for m,x in zip(masses,v))+MU*s1/h*sum(x*x for x in edges(v)))
            require(abs(w-ww)<1e-10*abs(ww)+1e-18,'work adjoint')
            require(abs(d-dd)<1e-10*abs(dd)+1e-18,'loss')
            a=lap(c,prev); aa=lap(c,a); av=lap(c,v); nodal=c.nodal(f)
            for i in range(c.n+1):
                if c.pinned(i):
                    continue
                # Check the discrete momentum equation directly, scaled for cancellation.
                lhs=(q[i]-2*prev[i]+last_prev[i])
                rhs=dt**2*(nodal[i]/masses[i]-t/MU*a[i]-ei/MU*aa[i]-2*s0*v[i]-2*s1*av[i])
                require(abs(lhs-rhs)<1e-12+1e-8*abs(rhs),'momentum residual')
            rr=e-rows[j-1][5]-ww+dd
            require(abs(res-rr)<1e-16+1e-9*(abs(e)+abs(w)+d),'reported residual')
            max_res=max(max_res,abs(rr)); total_w+=ww; total_d+=dd; abs_w+=abs(ww)
        last_q,last_prev=q,prev
    scale=max(rows[0][5],abs_w,total_d,1e-20)
    balance=abs(rows[-1][5]-rows[0][5]-total_w+total_d)/scale
    require(balance<1e-8,'cumulative energy balance')
    return {'relative_balance':balance,'max_step_residual_J':max_res,'energy_initial_J':rows[0][5],
            'energy_final_J':rows[-1][5],'input_work_J':total_w,'loss_J':total_d}


def mode_error(c, rows):
    t,ei,s0,s1=c.parameters()
    k=(c.mode+0.5 if c.kind=='mixed' else c.mode)*math.pi/L
    omega2=t/MU*k*k+ei/MU*k**4
    a=4*math.sin(k*L/c.n/2)**2/(L/c.n)**2
    discrete_omega2=t/MU*a+ei/MU*a*a
    gamma=s0+s1*k*k
    gd=s0+s1*a
    shape=c.shape()
    # Scalar exact recurrence with the same Taylor initial condition, independent of grid stepping.
    b=(2-c.dt**2*discrete_omega2)/(1+c.dt*gd)
    d=-(1-c.dt*gd)/(1+c.dt*gd)
    old=1-c.dt**2*discrete_omega2/2
    cur=1.
    spatial_error=continuum_error=0.
    for j,row in enumerate(rows):
        time=j*c.dt
        if omega2==0:
            exact=1.
        else:
            wd=cmath.sqrt(omega2-gamma**2)
            exact=(math.exp(-gamma*time)*(cmath.cos(wd*time)+gamma/wd*cmath.sin(wd*time))).real
        spatial_error=max(spatial_error,max(abs(x-cur*y) for x,y in zip(row[-2],shape)))
        continuum_error=max(continuum_error,max(abs(x-exact*y) for x,y in zip(row[-2],shape)))
        old,cur=cur,b*cur+d*old
    require(spatial_error<2e-10,'analytic discrete mode')
    return {'discrete_mode_error_m':spatial_error,'continuum_error_m':continuum_error,
            'undamped_continuum_Hz':math.sqrt(omega2)/(2*math.pi),
            'undamped_discrete_Hz':2*math.asin(c.dt*math.sqrt(discrete_omega2)/2)/c.dt/(2*math.pi)}


def traveling_error(c, rows):
    # Exact d'Alembert solution of a fixed string via odd 2L periodic extension.
    speed=math.sqrt(20/MU)
    def odd(x):
        z=x % 2.0
        sign=1.0 if z<=1 else -1.0
        z=z if z<=1 else 2-z
        a=(z-0.3)/0.12
        return sign*c.amp*math.cos(math.pi*a/2)**4 if abs(a)<1 else 0.0
    error=0.
    for row in rows:
        time=row[1]; shift=speed*time/L
        error=max(error,max(abs(q-(odd(i/c.n-shift)+odd(i/c.n+shift))/2)
                            for i,q in enumerate(row[-2])))
    return error


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--oracle-self-test',action='store_true')
    args=parser.parse_args()
    run=oracle if args.oracle_self_test else native
    cases=[]; orders={}; errors={}
    for kind in ('flex','stiff','bar'):
        ee=[]
        for level,n in enumerate((24,48,96)):
            dt=0.0002/2**level if kind=='flex' else 0.0001/4**level
            c=Case(kind,n,dt,round(.02/dt),mode=3)
            rows=run(c); record=verify(c,rows)|mode_error(c,rows)
            cases.append({'case':c.args(),**record}); ee.append(record['continuum_error_m'])
        orders[kind]=[math.log2(a/b) for a,b in zip(ee,ee[1:])]
        errors[kind]=ee
        require(min(orders[kind])>1.75, f'{kind} joint refinement: {orders[kind]}')
    extra=[Case('damped',40,.00008,500,mode=4), Case('free',40,.0001,300,mode=2),
           Case('free',40,.0001,100,mode=0), Case('mixed',40,.0001,300,mode=2),
           Case('micro',40,.00008,400),Case('damped',40,.00008,350,amp=0,force=.02,drive=71),
           Case('pluck',40,.00008,350),Case('free',40,.0001,300,amp=0,force=.003,pos=0.0),
           Case('flex',40,.0001,300,amp=0,force=.01,pos=.004)]
    for c in extra:
        rows=run(c); record=verify(c,rows)
        if not c.force and c.kind!='pluck':
            record|=mode_error(c,rows)
        if c.kind=='micro':
            require(abs(record['undamped_continuum_Hz']-55*2**(3/19))<1e-10,'microtonal tuning')
            require(abs(record['undamped_discrete_Hz']/record['undamped_continuum_Hz']-1)<.001,'pitch resolution')
        if c.kind in ('damped','pluck') and not c.force:
            require(record['energy_final_J']<record['energy_initial_J'],'passive damping')
        cases.append({'case':c.args(),**record})
    pulse_errors=[]
    for n,dt in ((48,.0001),(96,.00005),(192,.000025)):
        c=Case('pulse',n,dt,round(.014/dt))
        rows=run(c); record=verify(c,rows)
        error=traveling_error(c,rows)
        cases.append({'case':c.args(),**record,'traveling_error_m':error})
        pulse_errors.append(error)
    pulse_orders=[math.log2(a/b) for a,b in zip(pulse_errors,pulse_errors[1:])]
    require(min(pulse_orders)>1.5 and pulse_errors[-1]<5e-5,'traveling wave/reflection convergence')
    orders['traveling']=pulse_orders; errors['traveling']=pulse_errors
    c=extra[5]; rows=run(c)
    require(rows==run(c),'determinism')
    corrupted=list(rows); bad=list(corrupted[10]); bad[6]+=1e-5; corrupted[10]=tuple(bad)
    try:
        verify(c,corrupted)
    except AssertionError:
        pass
    else:
        raise AssertionError('corrupt work not rejected')
    negative=[]
    for c in (Case('flex',40,.01,1),Case('stiff',40,.0002,1),Case('flex',40,.0001,1,amp=1),Case('flex',40,.0001,1,force=11)):
        if not args.oracle_self_test:
            result=subprocess.run(['cargo','run','--locked','-q','-p','mcore-physics','--bin','string-lab','--',*c.args()],cwd=ROOT,capture_output=True,text=True,timeout=120)
            require(result.returncode!=0 and not result.stdout,'negative native rejection')
            negative.append(c.args())
    # High-grid eigenmode beyond CFL: a reciprocal real root leaves unit circle.
    lam=1.05; b=2-4*lam*lam*math.sin(39*math.pi/80)**2
    root=max(abs((b+cmath.sqrt(b*b-4))/2),abs((b-cmath.sqrt(b*b-4))/2))
    require(root>1,'negative CFL witness')
    print(json.dumps({'status':'PASS','mode':'oracle-self-test' if args.oracle_self_test else 'native',
                      'platform':platform.platform(),'source_sha256':hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
                      'case_count':len(cases),'cases':cases,'orders':orders,'errors_m':errors,
                      'negative_native_cases':negative,'unstable_root':root,'corrupt_work_rejected':True},indent=2))


if __name__=='__main__':
    main()
