#!/usr/bin/env python3
"""Independent PH6 monolithic FDTD/midpoint reference; stdlib only."""
import argparse, array, json, math, re, struct, sys, tempfile, shutil
from pathlib import Path
from check_coupling import inverse
from check_runtime import invoke, compare
ROOT=Path(__file__).resolve().parents[2]
EXAMPLE=ROOT/'examples/physics-guitar'
RATE=48000; TAIL=2400; FRAMES=4500+TAIL
N=40; L=.65; EI=.00001; T=55.; K=800.; C=.04; R=.03; H=L/N
W=[1.,.65,-.4,.3]; BM=[.03,.018,.012,.008]
OMEGA=[2*math.pi*f for f in (100.,195.,370.,670.)]
BK=[m*w*w for m,w in zip(BM,OMEGA)]
BC=[2*m*w*z for m,w,z in zip(BM,OMEGA,(.035,.025,.035,.05))]
HZ=[110.,110.*2**(7/19)]
GATES=[[(0,1500,.75,True),(3000,4500,.5,False)],[(1500,3000,.6,False)]]
def dot(a,b): return sum(x*y for x,y in zip(a,b))
def lap(x):
    return [(2*q-(x[i-1] if i else 0.)-(x[i+1] if i+1<len(x) else 0.))/H**2 for i,q in enumerate(x)]
def weights(pos): return [max(0.,1-abs(i+1-pos*N)) for i in range(N-1)]
def reference(gates=GATES, coupling=True, pick=.21, frames=FRAMES, hz=HZ):
    ns=len(gates); n=N-1; nb=len(W); bidx=ns*n; fidx=bidx+nb; size=fidx+ns
    mu=[(T+EI*(math.pi/L)**2)/(2*L*f)**2 for f in hz[:ns]]
    sub=max(1,math.ceil(max(math.sqrt((T/H**2+4*EI/H**4)/m) for m in mu)/(RATE*.75)))
    dt=1/(RATE*sub); z=C+.5*dt*K if coupling else 0.; k=K if coupling else 0.
    g=weights(.95); p=weights(pick)
    q=[[0.]*n for _ in range(ns)]; prev=[x.copy() for x in q]; bq=[0.]*nb; bv=[0.]*nb
    cache={}; out=[]; sympathetic=0.; mute_loss=0.; max_res=0.; released=0.; peak_contact=0.; energy_at=[]
    def energy(q,prev,bq,bv):
        e=sum(.5*m*v*v+.5*k0*x*x for m,v,k0,x in zip(BM,bv,BK,bq))
        for i,(x,y) in enumerate(zip(q,prev)):
            dif=lambda a:[b-c for b,c in zip(a+[0.],[0.]+a)]
            e+=.5*mu[i]*H*sum(((a-b)/dt)**2 for a,b in zip(x,y))+.5*T/H*dot(dif(x),dif(y))+.5*EI*H*dot(lap(x),lap(y))
            gap=.5*dot(g,[a+b for a,b in zip(x,y)])-dot(W,bq)
            e+=.5*k*gap*gap
        return e
    def matrix(mutes):
        a=[[0.]*size for _ in range(size)]
        for s,m in enumerate(mu):
            off=s*n; factor=dt/(2*m*H)
            for i in range(n):
                for j in range(n):
                    lapij=(2. if i==j else -1. if abs(i-j)==1 else 0.)/H**2
                    a[off+i][off+j]=(1+dt*1.8 if i==j else 0.)+dt*.00012*lapij+factor*mutes[s]*g[i]*g[j]
                a[off+i][fidx+s]=factor*g[i]; a[fidx+s][off+i]=-z*g[i]
            a[fidx+s][fidx+s]=1.
            for j in range(nb): a[fidx+s][bidx+j]=z*W[j]
        for i in range(nb):
            for j in range(nb): a[bidx+i][bidx+j]=(BM[i]+dt*BC[i]/2+dt*dt*BK[i]/4 if i==j else 0.)+dt*R*W[i]*W[j]/2
            for s in range(ns): a[bidx+i][fidx+s]=-dt*W[i]/2
        return inverse(a)
    for frame in range(frames):
        avg=0.; active=[]; mutes=[]
        for gs in gates:
            gate=next((g for g in gs if g[0]<=frame<g[1]),None); past=[g for g in gs if g[1]<=frame]
            active.append(gate);mutes.append(.8 if gate is None and past and not past[-1][3] else 0.)
        key=tuple(mutes)
        if key not in cache: cache[key]=matrix(mutes)
        inv=cache[key]
        for si in range(sub):
            before=energy(q,prev,bq,bv); forces=[]; rhs=[]
            for j,(x,y) in enumerate(zip(q,prev)):
                gate=active[j]; fp=0.
                if gate:
                    elapsed=frame-gate[0]+(si+.5)/sub;attack=min(RATE*.003,gate[1]-gate[0])
                    if elapsed<attack and gate[2]>0:fp=220*max(0.,.0018*gate[2]*elapsed/attack-dot(p,x))
                forces.append(fp);peak_contact=max(peak_contact,fp)
                a=lap(x);aa=lap(a);m=mu[j]
                rhs.extend((u-v)/dt+dt/2*(fp*w/(m*H)-(T*ac+EI*ac2)/m) for u,v,w,ac,ac2 in zip(x,y,p,a,aa))
            if frame==144: released=max(released,forces[0])
            rhs.extend(m*v-dt*k0*x/2 for m,v,k0,x in zip(BM,bv,BK,bq))
            rhs.extend(k*(.5*dot(g,[a+b for a,b in zip(x,y)])-dot(W,bq)) for x,y in zip(q,prev))
            sol=[dot(row,rhs) for row in inv];vs=[sol[i*n:(i+1)*n] for i in range(ns)];mid=sol[bidx:fidx];vm=dot(W,mid)
            work=dt*sum(f*dot(p,v) for f,v in zip(forces,vs)); loss=dt*sum(c*v*v for c,v in zip(BC,mid))+dt*R*vm*vm
            for j,v in enumerate(vs):
                vv=dot(g,v);ml=dt*mutes[j]*vv*vv; mute_loss+=ml
                loss+=ml+dt*(C if coupling else 0.)*(vv-vm)**2+2*dt*mu[j]*H*1.8*dot(v,v)+2*dt*mu[j]*H*.00012*dot(v,lap(v))
            q,prev=[[a+2*dt*b for a,b in zip(x,v)] for x,v in zip(prev,vs)],q
            bq=[x+dt*v for x,v in zip(bq,mid)];bv=[2*v-u for v,u in zip(mid,bv)]
            after=energy(q,prev,bq,bv);max_res=max(max_res,abs(after-before-work+loss)/max(before+after+abs(work)+loss,1e-24))
            if ns>1 and frame<1500: sympathetic=max(sympathetic,max(map(abs,q[1])))
            avg+=vm
        out.append(30*avg/sub/math.sqrt(2))
        if frame in (143,1499,2999,frames-1): energy_at.append(energy(q,prev,bq,bv))
    return out,dict(peak=max(map(abs,out)),sympathetic_displacement_m=sympathetic,mute_loss_j=mute_loss,relative_energy_residual=max_res,contact_peak_n=peak_contact,contact_after_release_n=released,energy_at_j=energy_at)
def read_wav(path, frames=FRAMES):
    raw=path.read_bytes(); assert raw[:4]==b'RIFF' and raw[8:12]==b'WAVE'
    offset=12; samples=None;fmt=None
    while offset+8<=len(raw):
        key=raw[offset:offset+4];size=struct.unpack_from('<I',raw,offset+4)[0];chunk=raw[offset+8:offset+8+size]
        if key==b'fmt ':fmt=struct.unpack_from('<HHI',chunk)
        if key==b'data':
            samples=array.array('f');samples.frombytes(chunk)
            if sys.byteorder!='little':samples.byteswap()
        offset+=8+size+(size%2)
    assert fmt==(3,2,RATE) and samples is not None and len(samples)==frames*2
    assert all(math.isfinite(x) and abs(x)<1 for x in samples)
    assert all(a==b for a,b in zip(samples[::2],samples[1::2]))
    return samples[::2]
def main():
    ap=argparse.ArgumentParser();ap.add_argument('--oracle-self-test',action='store_true');args=ap.parse_args()
    ref,r=reference();assert 1e-6<r['peak']<.8,r
    assert r['relative_energy_residual']<1e-9 and r['sympathetic_displacement_m']>1e-9 and r['mute_loss_j']>0 and r['contact_peak_n']>0 and r['contact_after_release_n']==0,r
    disconnected,d=reference(coupling=False,frames=500);assert not any(disconnected) and d['sympathetic_displacement_m']==0
    alternate,_=reference(pick=.38,frames=500);assert max(abs(a-b) for a,b in zip(ref,alternate))>1e-6
    assert max(map(abs,ref[150:1500]))>1e-6 and max(map(abs,ref[4500:]))>1e-6
    try: compare([0.]*FRAMES,ref)
    except AssertionError: pass
    else: raise AssertionError('silent solver accepted')
    ref11,r11=reference(hz=[110.,110.*2**(7/11)])
    assert r11['relative_energy_residual']<1e-9 and 1e-6<r11['peak']<.8
    r['11edo']=r11
    r.update(status='PASS',mode='oracle-self-test' if args.oracle_self_test else 'native',frames=FRAMES)
    if not args.oracle_self_test:
        with tempfile.TemporaryDirectory() as td:
            root=Path(td);target=root/'g.wav'
            def render(project,block=256,valid=True):
                log=invoke(['render',project,'--sample-rate',RATE,'--block-size',block,'--voices',1,'--format','float32','--tail-frames',TAIL,'--output',target,'--force'],valid)
                if not valid:return log
                match=re.search(r'overload (\d+) sample\(s\), clipped (\d+) sample\(s\), started (\d+) note\(s\), stolen (\d+) voice\(s\)',log)
                assert match and list(map(int,match.groups()))==[0,0,3,0],log
                return read_wav(target)
            a=render(EXAMPLE,64);b=render(EXAMPLE,256);assert a==b
            r['native_waveform_error']=compare(a,ref)
            proj=root/'case';shutil.copytree(EXAMPLE,proj);entry=proj/'score/main.mcore';score=entry.read_text()
            entry.write_text(score.replace('master(gain: 1,','master(gain: 1/2,'));compare(render(proj),[.5*x for x in ref])
            entry.write_text(score.replace('edo(19,','edo(11,'));r['native_11edo_error']=compare(render(proj),ref11)
            entry.write_text(score.replace('at 1/8','at 0'));render(proj,valid=False)
            entry.write_text(score.replace('articulation: tenuto','articulation: legato'));render(proj,valid=False)
            demo=ROOT/'examples/physics-guitar-demo'
            invoke(['check',demo])
            log=invoke(['render',demo,'--sample-rate',RATE,'--block-size',256,'--voices',1,'--format','float32','--tail-frames',96000,'--output',target,'--force'])
            match=re.search(r'overload (\d+) sample\(s\), clipped (\d+) sample\(s\), started (\d+) note\(s\), stolen (\d+) voice\(s\)',log)
            assert match and list(map(int,match.groups()))==[0,0,44,0],log
            demo_samples=read_wav(target,frames=664000)
            r['demo_peak']=max(map(abs,demo_samples));assert r['demo_peak']>1e-5
            r['block_invariant']=True;r['mixer_gain']=True;r['negative_cases']=2;r['demo_parse']=True
    print(json.dumps(r,indent=2))
if __name__=='__main__':main()
