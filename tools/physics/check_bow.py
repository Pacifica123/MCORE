#!/usr/bin/env python3
"""PH7 independent monolithic equations and bisection friction oracle; stdlib only."""
import argparse, csv, io, json, math, subprocess
from pathlib import Path
from dataclasses import dataclass
from check_coupling import inverse
ROOT=Path(__file__).resolve().parents[2]
L,MU,S0=.33,.0005,2.
BM=.005; BK=BM*(2*math.pi*270)**2; BC=2*BM*2*math.pi*270*.035
K,C,RAD=180.,.04,.02

def dot(a,b): return sum(x*y for x,y in zip(a,b))
def weights(n,pos): return [max(0.,1.-abs(pos/(L/n)-j)) for j in range(1,n)]
@dataclass(frozen=True)
class Case:
    name:str
    n:int=48
    dt:float=.5/(440*48)
    steps:int=2000
    md:float=.3
    sigma1:float=0.
    kind:str='rigid'
    gesture:str='hold'
    freq:float=220.
    ms:float=.3
    transition:float=.3
    def args(self): return list(map(str,(self.kind,self.n,self.dt,self.steps,self.ms,self.md,self.transition,self.sigma1,self.freq,self.gesture)))
    def controls(self,i):
        t=i*self.dt
        if self.gesture=='hold': return .12*L,.1*min(t/.025,1.),.4
        if self.gesture=='sweep': return L*(.12+.18*max(0.,min(1.,1.-abs(2*t/.12-1)))),.1*min(t/.025,1.),.4
        period=.03 if self.gesture=="repeat" else .06
        j=int(t/period);local=t-j*period
        return L*.12,.1 if j%2==0 else -.1,.4*min(1.,local/.002)*max(0.,min(1.,(.018-local)/.002))

def root(free,y,vb,normal,c):
    cap=normal*c.ms;floor=normal*c.md;delta=vb-free
    assert y>0 and 1-y*(cap-floor)/c.transition>=.05
    if normal==0:return 0.,0
    if abs(delta)<=y*cap:return delta/y,1
    # Solve relative speed, not the Rust closed-form force.
    a,b=0.,abs(delta)
    for _ in range(48):
        mid=(a+b)/2;force=max(floor,cap-(cap-floor)*mid/c.transition)
        if mid+y*force<abs(delta):a=mid
        else:b=mid
    return math.copysign(max(floor,cap-(cap-floor)*(a+b)/2/c.transition),delta),2

class Ref:
    def __init__(self,c):
        self.c=c;self.n=c.n-1;self.h=L/c.n;self.mass=MU*self.h;self.tension=MU*(2*L*c.freq)**2
        self.z=C+c.dt*K/2;self.loaded=c.kind=='loaded';self.b=weights(c.n,.10*L)
        n=self.n;dt=c.dt;r=dt*c.sigma1/self.h**2
        self.d=[1+dt*S0+2*r]*n;self.lower=[0.]+[-r]*(n-1);self.upper=-r
        for i in range(1,n):self.lower[i]/=self.d[i-1];self.d[i]-=self.lower[i]*self.upper
        if self.loaded:
            A=[[0.]*(n+2) for _ in range(n+2)]
            for i in range(n):
                A[i][i]=1+dt*S0+2*r
                if i:A[i][i-1]=-r
                if i+1<n:A[i][i+1]=-r
                A[i][-1]=dt*self.b[i]/(2*self.mass)
            A[n][n]=BM+dt*(BC+RAD)/2+dt*dt*BK/4;A[n][-1]=-dt/2
            A[-1]=[-self.z*x for x in self.b]+[self.z,1.]
            self.inv=inverse(A)
    def solve(self,rhs):
        if self.loaded:return [dot(row,rhs) for row in self.inv]
        x=list(rhs)
        for i in range(1,self.n):x[i]-=self.lower[i]*x[i-1]
        x[-1]/=self.d[-1]
        for i in range(self.n-2,-1,-1):x[i]=(x[i]-self.upper*x[i+1])/self.d[i]
        return x
    def energy(self,q,p,bq,bv):
        dt=self.c.dt;qa=[0.]+q+[0.];pa=[0.]+p+[0.]
        e=.5*self.mass*sum(((x-y)/dt)**2 for x,y in zip(q,p))+self.tension/(2*self.h)*sum((qa[i+1]-qa[i])*(pa[i+1]-pa[i]) for i in range(self.n+1))
        if self.loaded:e+=.5*(BM*bv*bv+BK*bq*bq+K*(dot(self.b,[(x+y)/2 for x,y in zip(q,p)])-bq)**2)
        return e
    def trajectory(self,reset=False,force_trace=None,check_contact=True):
        c=self.c;dt=c.dt;n=self.n;q=[0.]*n;p=q.copy();bq=bv=0.;rows=[];cache={};old_normal=0.
        for i in range(c.steps):
            pos,vb,normal=c.controls(i)
            if reset and normal>0 and old_normal==0:q=[0.]*n;p=q.copy();bq=bv=0.
            old_normal=normal;qa=[0.]+q+[0.]
            rhs=[(q[j]-p[j])/dt+dt*self.tension/(2*self.mass*self.h)*(qa[j+2]-2*qa[j+1]+qa[j]) for j in range(n)]
            if self.loaded:rhs += [BM*bv-dt*BK*bq/2,K*(dot(self.b,[(x+y)/2 for x,y in zip(q,p)])-bq)]
            if pos not in cache:
                w=weights(c.n,pos);resp=self.solve([dt*x/(2*self.mass) for x in w]+([0.,0.] if self.loaded else []));y=dot(w,resp)
                if len(cache)<4096:cache[pos]=(w,resp,y)
            else:w,resp,y=cache[pos]
            free=self.solve(rhs);free_port=dot(w,free);f,mode=root(free_port,y,vb,normal,c)
            if force_trace is not None:
                # Reconstruct the linear mechanical state from the native force history.
                # Check the independently solved contact BEFORE using the recorded force.
                # Thus replay cannot conceal a wrong force behind a matching trajectory.
                observed=force_trace[i]
                if check_contact:
                    assert_close(observed['force_N'],f,c.name,i+1,'replay_contact_force_N')
                    if observed['mode']!=mode:
                        boundary=abs(abs(vb-free_port)-y*normal*c.ms)
                        assert {observed['mode'],mode}=={1,2} and boundary<=1e-8, (c.name,i+1,'replay_contact_mode',observed['mode'],mode,boundary)
                f=observed['force_N']
            sol=[a+f*b for a,b in zip(free,resp)];v=sol[:n];contact=dot(w,v);relative=vb-contact
            nextq=[x+2*dt*y for x,y in zip(p,v)];heat=max(0.,dt*f*relative);va=[0.]+v+[0.]
            loss=2*dt*S0*self.mass*dot(v,v)+2*dt*MU*c.sigma1/self.h*sum((va[j+1]-va[j])**2 for j in range(n+1))
            olde=self.energy(q,p,bq,bv);bodyvel=0.
            if self.loaded:
                bodyvel=sol[n];loss+=dt*((BC+RAD)*bodyvel**2+C*(dot(self.b,v)-bodyvel)**2);bq+=dt*bodyvel;bv=2*bodyvel-bv
            e=self.energy(nextq,q,bq,bv);work=dt*f*vb
            rows.append(dict(step=i+1,time_s=i*dt,position_m=pos,speed_m_s=vb,normal_N=normal,mode=mode,force_N=f,velocity_m_s=contact,relative_m_s=relative,bridge_N=self.tension*nextq[0]/self.h,body_velocity_m_s=bodyvel,energy_J=e,source_work_J=work,friction_loss_J=heat,resonator_loss_J=loss,residual_J=e-olde-work+heat+loss));p,q=q,nextq
        return rows

def verify(rows,c):
    assert len(rows)==c.steps
    total=loss=absolute=prev=maxdef=0.;modes=set()
    for i,row in enumerate(rows):
        assert all(math.isfinite(x) for x in row.values())
        pos,vb,normal=c.controls(i)
        assert int(row['step'])==i+1 and abs(row['time_s']-i*c.dt)<1e-12
        for key,x in [('position_m',pos),('speed_m_s',vb),('normal_N',normal)]:assert abs(row[key]-x)<1e-10
        f=row['force_N'];v=row['velocity_m_s'];r=vb-v;mode=int(row['mode']);modes.add(mode)
        assert abs(r-row['relative_m_s'])<1e-8
        assert row['energy_J']>=0 and row['resonator_loss_J']>=0 and row['friction_loss_J']>=0
        if mode==0:assert normal==0 and abs(f)<1e-12
        elif mode==1:assert normal>0 and abs(r)<1e-8 and abs(f)<=normal*c.ms+1e-9
        elif mode==2:assert normal>0 and f*r>=-1e-10 and abs(abs(f)-normal*max(c.md,c.ms-(c.ms-c.md)*abs(r)/c.transition))<1e-8
        else:raise AssertionError('invalid mode')
        w=c.dt*f*vb;h=c.dt*f*r
        assert abs(row['source_work_J']-w)<1e-12 and abs(row['friction_loss_J']-h)<1e-12
        d=row['energy_J']-prev-w+row['friction_loss_J']+row['resonator_loss_J'];prev=row['energy_J'];assert abs(d-row['residual_J'])<1e-11
        maxdef=max(maxdef,abs(d));total+=w;absolute+=abs(w);loss+=row['friction_loss_J']+row['resonator_loss_J']
    balance=abs(prev-total+loss)/max(absolute,1e-24);assert balance<1e-8 and maxdef<1e-11
    def ac(part):
        x=[r['bridge_N'] for r in part];mean=sum(x)/len(x);return math.sqrt(sum((v-mean)**2 for v in x)/len(x))
    late=rows[3*len(rows)//4:];earlier=rows[len(rows)//2:3*len(rows)//4];raw_slips=sum(a['mode']!=2 and b['mode']==2 for a,b in zip(late,late[1:]))
    return dict(relative_balance=balance,max_step_defect_J=maxdef,modes=sorted(modes),bridge_ac_rms_N=ac(late),earlier_ac_rms_N=ac(earlier),raw_slip_entries_per_second=raw_slips/(len(late)*c.dt),stick_fraction=sum(r['mode']==1 for r in late)/len(late),body_peak_m_s=max(abs(r['body_velocity_m_s']) for r in rows))

def assert_close(actual,expected,case,step,key):
    assert abs(actual-expected)<=2e-8+2e-6*abs(expected),(case,key,step,actual,expected)

def compare(a,b,case):
    assert len(a)==len(b),(case,'trace length')
    for x,y in zip(a,b):
        for key in x:
            if key=='mode':continue
            assert_close(x[key],y[key],case,x['step'],key)

def qualify_trajectory(rows,ref,c):
    # A short startup comparison is a useful end-to-end regression, not a
    # claim of predictability over an arbitrary nonlinear time horizon.
    prefix=128 if c.md!=c.ms else c.steps
    compare(rows[:prefix],ref[:prefix],c.name+' autonomous')
    # All steps, including late nonlinear regime switches, are tested against
    # an independent monolithic mechanical evolution and bisection contact.
    replay=Ref(c).trajectory(force_trace=rows)
    compare(rows,replay,c.name+' forced replay')
    return dict(autonomous_steps=prefix,replay_steps=len(replay))

def native(c):
    cmd=['cargo','run','--release','--locked','-q','-p','mcore-physics','--bin','bow-lab','--',*c.args()]
    result=subprocess.run(cmd,cwd=ROOT,check=True,capture_output=True,text=True)
    return [{k:float(v) for k,v in r.items()} for r in csv.DictReader(io.StringIO(result.stdout))]

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--oracle-self-test',action='store_true');args=parser.parse_args()
    cases=[Case('L03-coarse',dt=.75/(440*48),steps=4500),Case('L03-fine',n=96,dt=.75/(440*96),steps=9000),Case('loaded-sweep',kind='loaded',n=24,dt=.5/(440*24),steps=2600,md=.15,sigma1=.01,gesture='sweep'),Case('repeat',n=32,dt=.5/(440*32),steps=round(.12/(.5/(440*32))),md=.15,sigma1=.01,gesture='repeat'),Case('repeat-slow',n=32,dt=.5/(440*32),steps=round(.24/(.5/(440*32))),md=.15,sigma1=.01,gesture='repeat-slow'),Case('microtonal',n=32,dt=.000025,steps=1000,freq=220*2**(3/19)),Case('weak-coarse',steps=round(.35/(.5/(440*48))),md=.15,sigma1=.01),Case('weak-fine',n=96,dt=.5/(440*96),steps=round(.35/(.5/(440*96))),md=.15,sigma1=.01),Case('coulomb-long',steps=round(.35/(.5/(440*48))),sigma1=.01)]
    results={};refs={}
    for c in cases:
        ref=Ref(c).trajectory();refs[c.name]=ref;stats=verify(ref,c)
        if not args.oracle_self_test:
            rows=native(c);ns=verify(rows,c)
            coverage=qualify_trajectory(rows,ref,c)
            if c.name.startswith('weak'):assert .65*stats['bridge_ac_rms_N']<ns['bridge_ac_rms_N']<1.4*stats['bridge_ac_rms_N']
            if c.name.startswith('repeat'):assert max(abs(a['bridge_N']-b['bridge_N']) for a,b in zip(rows,Ref(c).trajectory(reset=True)))>1e-3
            stats=ns
        else:
            coverage=qualify_trajectory(ref,ref,c)
        stats.update(coverage)
        results[c.name]=stats
    for name in ('weak-coarse','weak-fine'):
        assert results[name]['bridge_ac_rms_N']>.015 and results[name]['bridge_ac_rms_N']>.55*results[name]['earlier_ac_rms_N']
        assert set(results[name]['modes'])=={1,2}
    assert results['weak-coarse']['bridge_ac_rms_N']>5*results['coulomb-long']['bridge_ac_rms_N']
    assert results['loaded-sweep']['body_peak_m_s']>1e-6
    for name in ('repeat','repeat-slow'):
        repeat=next(c for c in cases if c.name==name);reset=Ref(repeat).trajectory(reset=True)
        assert max(abs(a['bridge_N']-b['bridge_N']) for a,b in zip(reset,refs[name]))>1e-3
        assert set(results[name]['modes'])=={0,1,2}
    corrupted=[dict(r) for r in refs['L03-coarse']];corrupted[100]['friction_loss_J']+=.01
    try:verify(corrupted,cases[0])
    except AssertionError:pass
    else:raise AssertionError('corrupt ledger accepted')
    # Negative controls: a wrong contact force with an internally consistent
    # forced mechanical trajectory, and a corrupted mechanical observation.
    c=Case('replay-negative-control',steps=700,md=.15,sigma1=.01)
    baseline=Ref(c).trajectory()
    bad_force=[dict(r) for r in baseline]
    bad_force[300]['force_N']+=.001
    consistent_wrong=Ref(c).trajectory(force_trace=bad_force,check_contact=False)
    # Mechanical comparison alone accepts a self-consistent forced trajectory;
    # local contact qualification must reject its incorrect force history.
    try:qualify_trajectory(consistent_wrong,baseline,c)
    except AssertionError as exc:
        assert 'replay_contact_force_N' in str(exc),str(exc)
    else:raise AssertionError('incorrect force history accepted')
    bad_motion=[dict(r) for r in baseline];bad_motion[500]['bridge_N']+=.001
    try:qualify_trajectory(bad_motion,baseline,c)
    except AssertionError as exc:
        assert 'forced replay' in str(exc),str(exc)
    else:raise AssertionError('incorrect mechanical observation accepted')
    sensitivity=None
    if args.oracle_self_test:
        # Deliberately change floating-point evaluation, not the contact law.
        c=next(c for c in cases if c.name=='loaded-sweep')
        global dot
        original_dot=dot
        try:
            dot=lambda a,b:math.fsum(x*y for x,y in zip(a,b))
            alternate=Ref(c);alternate.tension=math.nextafter(alternate.tension,math.inf)
            alternate_rows=alternate.trajectory()
        finally:dot=original_dot
        verify(alternate_rows,c)
        coverage=qualify_trajectory(alternate_rows,refs[c.name],c)
        sensitivity=dict(coverage)
        try:compare(alternate_rows[:400],refs[c.name][:400],c.name+' old gate')
        except AssertionError as exc:sensitivity['old_gate_first_failure']=str(exc)
        else:sensitivity['old_gate_first_failure']=None
    print(json.dumps(dict(sensitivity=sensitivity,status='PASS',replay_negative_controls=2,mode='oracle-self-test' if args.oracle_self_test else 'native',helmholtz='UNQUALIFIED',cases=results,reset_counterexample=True,corrupt_ledger_rejected=True),indent=2))
if __name__=='__main__':main()
