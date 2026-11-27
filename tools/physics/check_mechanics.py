#!/usr/bin/env python3
"""PH2 synthetic qualification; default requires native Rust, no fallback.
--oracle-self-test validates the harness using a Python solver transcription.
All native traces are compared with independent RK4 and physical identities.
"""
from __future__ import annotations

import argparse
import csv
import hashlib
import io
import json
import math
import platform
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def mv(a, x):
    return [dot(row, x) for row in a]


@dataclass(frozen=True)
class Case:
    name: str
    dt: float = 0.001
    steps: int = 1000
    amplitude: float = 0.01
    force: float = 0.0

    def args(self):
        return [self.name, *map(str, (self.dt, self.steps, self.amplitude, self.force))]


def model(name):
    if name == 'coupled':
        return [0.02, 0.04], [[32., -12.], [-12., 47.]], [[.03, -.03], [-.03, .03]], 0.
    if name == 'modal':
        m = [.02, .04, .01]
        w = [math.tau * f for f in [4., 7., 12.3]]
        k = [mi * wi**2 for mi, wi in zip(m, w)]
        c = [2 * mi * wi * z for mi, wi, z in zip(m, w, [.03, .04, .02])]
        return m, [[k[i] if i == j else 0. for j in range(3)] for i in range(3)], [
            [c[i] if i == j else 0. for j in range(3)] for i in range(3)], 0.
    require(name in ('duffing', 'duffing-damped', 'duffing-linear'), 'unknown fixture')
    return [.02], [[20.]], [[0. if name == 'duffing' else .04]], (
        0. if name == 'duffing-linear' else 20000.)


def fixture(case):
    m, k, c, alpha = model(case.name)
    n = len(m)
    f = [case.force if i == 0 or case.name == 'modal' else 0. for i in range(n)]
    q = [case.amplitude] + [0.] * (n - 1)
    return m, k, c, alpha, f, q, [0.] * n


def energy(m, k, alpha, q, v):
    return .5 * (dot(m, [x*x for x in v]) + dot(q, mv(k, q))) + alpha*q[0]**4/4


def fields(n):
    return ['step', 'time_s'] + [x for i in range(n) for x in (f'q{i}_m', f'v{i}_m_s')] + [
        'energy_J', 'work_J', 'loss_J', 'param_work_J', 'residual_J']


def solve(a, b):
    """Partial-pivot elimination (Python complex supported). For analytic FRF use
    direct scalar/2x2 expressions below, rather than sharing this solver.
    """
    n = len(b)
    a = [list(row) + [rhs] for row, rhs in zip(a, b)]
    for i in range(n):
        p = max(range(i, n), key=lambda j: abs(a[j][i]))
        a[i], a[p] = a[p], a[i]
        for j in range(i+1, n):
            r = a[j][i]/a[i][i]
            for l in range(i, n+1):
                a[j][l] -= r*a[i][l]
    x = [0.] * n
    for i in reversed(range(n)):
        x[i] = (a[i][n] - dot(a[i][i+1:n], x[i+1:]))/a[i][i]
    return x


def transcription(case):
    """Harness witness, independent elimination/Newton, not native evidence."""
    m, k, c, alpha, f, q, v = fixture(case)
    n, dt = len(m), case.dt
    h = dt/2
    mat = [[(m[i] if i == j else 0.) + h*c[i][j] + h*h*k[i][j]
            for j in range(n)] for i in range(n)]
    stream = io.StringIO()
    writer = csv.writer(stream, lineterminator='\n')
    writer.writerow(fields(n))
    e = energy(m, k, alpha, q, v)
    writer.writerow([0, 0, *[z for pair in zip(q, v) for z in pair], e, 0, 0, 0, 0])
    for step in range(1, case.steps+1):
        kq = mv(k, q)
        u = solve(mat, [mi*vi + h*(fi-ki) for mi, vi, fi, ki in zip(m, v, f, kq)])
        if alpha:
            for _ in range(12):
                p = q[0]+dt*u[0]
                a = q[0]
                g = (a+p)*(k[0][0]/2+alpha*(a*a+p*p)/4)
                r = 2*m[0]/dt*(u[0]-v[0])+c[0][0]*u[0]+g-f[0]
                slope = 2*m[0]/dt+c[0][0]+dt*(k[0][0]/2+alpha*(a*a+2*a*p+3*p*p)/4)
                u[0] -= r/slope
        q = [qi+dt*ui for qi, ui in zip(q, u)]
        v = [2*ui-vi for ui, vi in zip(u, v)]
        en = energy(m, k, alpha, q, v)
        work, loss = dt*dot(f, u), dt*dot(u, mv(c, u))
        writer.writerow([step, step*dt, *[z for pair in zip(q, v) for z in pair], en,
                         work, loss, 0, en-e-work+loss])
        e = en
    return stream.getvalue()


def native(args, reject=False):
    result = subprocess.run(['cargo', 'run', '--locked', '--quiet', '-p', 'mcore-physics',
                             '--bin', 'mechanics-lab', '--', *args], cwd=ROOT,
                            text=True, capture_output=True, timeout=120)
    if reject:
        require(result.returncode != 0 and 'mechanics-lab:' in result.stderr,
                f'expected domain error: {args}: {result.stderr}')
        return None
    require(result.returncode == 0, f'native failure: {args}: {result.stderr}')
    return result.stdout


def rk4_step(x, dt, derivative):
    a = derivative(x)
    b = derivative([v + dt*u/2 for v, u in zip(x, a)])
    c = derivative([v + dt*u/2 for v, u in zip(x, b)])
    d = derivative([v + dt*u for v, u in zip(x, c)])
    return [v + dt*(aa+2*bb+2*cc+dd)/6 for v, aa, bb, cc, dd in zip(x, a, b, c, d)]


def reference(case, subdivisions=16):
    m, k, c, alpha, f, q, v = fixture(case)
    n = len(m)
    def derivative(x):
        q, v = x[:n], x[n:]
        spring = mv(k, q)
        spring[0] += alpha*q[0]**3
        damping = mv(c, v)
        return v + [(fi-si-di)/mi for fi, si, di, mi in zip(f, spring, damping, m)]
    x = q+v
    yield x
    for _ in range(case.steps):
        for _ in range(subdivisions):
            x = rk4_step(x, case.dt/subdivisions, derivative)
        yield x


def verify(case, trace):
    m, k, c, alpha, f, q0, v0 = fixture(case)
    n, dt = len(m), case.dt
    reader = csv.DictReader(io.StringIO(trace))
    require(reader.fieldnames == fields(n), 'CSV schema')
    rows = list(reader)
    require(len(rows) == case.steps+1, 'trace length')
    q_prev, v_prev = q0, v0
    e0 = e_prev = energy(m, k, alpha, q0, v0)
    work = loss = abs_work = max_q = max_v = max_defect = max_balance = max_momentum = 0.
    # A smaller reference step guards against a coincidentally biased RK4 witness.
    reference_coarse = reference(case, 8)
    max_ref_q = max_ref_v = 0.
    crossings = []
    for i, (raw, exact, coarse) in enumerate(zip(rows, reference(case), reference_coarse)):
        require(None not in raw and all(v is not None for v in raw.values()), 'malformed CSV')
        r = {key: float(v) for key, v in raw.items()}
        require(all(math.isfinite(v) for v in r.values()), 'nonfinite trace')
        require(r['step'] == i and abs(r['time_s']-i*dt) < 1e-12, 'time alignment')
        q, v = [r[f'q{j}_m'] for j in range(n)], [r[f'v{j}_m_s'] for j in range(n)]
        e = energy(m, k, alpha, q, v)
        require(abs(e-r['energy_J']) < 2e-12, 'energy report')
        require(r['param_work_J'] == 0., 'unexpected parameter work')
        max_q = max(max_q, max(abs(a-b) for a,b in zip(q, exact[:n])))
        max_v = max(max_v, max(abs(a-b) for a,b in zip(v, exact[n:])))
        max_ref_q = max(max_ref_q, max(abs(a-b) for a,b in zip(coarse[:n], exact[:n])))
        max_ref_v = max(max_ref_v, max(abs(a-b) for a,b in zip(coarse[n:], exact[n:])))
        if i == 0:
            require(q == q0 and v == v0, 'initial state')
            require(all(r[key] == 0 for key in ('work_J','loss_J','residual_J')), 'initial ledger')
            continue
        u = [(a+b)/2 for a,b in zip(v,v_prev)]
        qmid = [(a+b)/2 for a,b in zip(q,q_prev)]
        spring = mv(k, qmid)
        spring[0] += alpha*(q[0]+q_prev[0])*(q[0]**2+q_prev[0]**2)/4
        damp = mv(c,u)
        for j in range(n):
            require(abs(q[j]-q_prev[j]-dt*u[j]) < 1e-12, 'midpoint kinematics')
            defect = abs(m[j]*(v[j]-v_prev[j])/dt - f[j]+spring[j]+damp[j])
            max_momentum = max(max_momentum, defect)
            require(defect < 1e-9, f'momentum defect {defect}')
        w, d = dt*dot(f,u), dt*dot(u,damp)
        require(d >= -1e-15, 'active loss')
        require(abs(w-r['work_J']) < 2e-12 and abs(d-r['loss_J']) < 2e-12, 'work/loss report')
        defect = e-e_prev-w+d
        require(abs(defect-r['residual_J']) < 2e-12, 'residual report')
        work += w
        loss += d
        abs_work += abs(w)
        scale = max(e0+abs_work, 1e-12)
        max_defect = max(max_defect, abs(defect)/scale)
        max_balance = max(max_balance, abs(e-e0-work+loss)/scale)
        if q_prev[0] > 0 >= q[0]:
            crossings.append((i-1+q_prev[0]/(q_prev[0]-q[0]))*dt)
        q_prev, v_prev, e_prev = q,v,e
    require(max_defect < 1e-9 and max_balance < 1e-9, 'energy balance')
    require(max_ref_q < 1e-8 and max_ref_v < 1e-6, 'RK4 reference refinement')
    return {'case': case.__dict__, 'max_q_error_m':max_q, 'max_v_error_m_s':max_v,
            'rk4_refinement_q_m':max_ref_q, 'rk4_refinement_v_m_s':max_ref_v,
            'max_step_relative_defect':max_defect, 'max_balance_relative':max_balance,
            'max_momentum_defect_N':max_momentum,
            'period_s': crossings[1]-crossings[0] if len(crossings)>1 else None,
            'trace_sha256':hashlib.sha256(trace.encode()).hexdigest()}


def analytic_frf(name, freq):
    m,k,c,_ = model(name)
    n,w = len(m),math.tau*freq
    z = [[complex(k[i][j] - (m[i]*w*w if i==j else 0.), w*c[i][j])
          for j in range(n)] for i in range(n)]
    if name == 'coupled':
        det = z[0][0]*z[1][1]-z[0][1]*z[1][0]
        inv = [[z[1][1]/det,-z[0][1]/det],[-z[1][0]/det,z[0][0]/det]]
    else:
        inv = [[1/z[i][i] if i==j else 0j for j in range(n)] for i in range(n)]
    return [[1j*w*x for x in row] for row in inv]


def frf_transcription(name, freq):
    m,k,c,_ = model(name)
    n,w = len(m),math.tau*freq
    a = [[complex(k[i][j]-(m[i]*w*w if i==j else 0.),w*c[i][j])
          for j in range(n)] for i in range(n)]
    stream = io.StringIO()
    writer = csv.writer(stream, lineterminator='\n')
    writer.writerow(['frequency_hz','input','output','re','im'])
    for i in range(n):
        x = solve(a, [float(i==j) for j in range(n)])
        for j,y in enumerate(x):
            y *= 1j*w
            writer.writerow([freq,i,j,y.real,y.imag])
    return stream.getvalue()


def verify_frf(name, freq, trace):
    expected = analytic_frf(name,freq)
    n = len(expected)
    reader = csv.DictReader(io.StringIO(trace))
    require(reader.fieldnames == ['frequency_hz','input','output','re','im'], 'FRF schema')
    y = [[None]*n for _ in range(n)]
    for r in reader:
        i,j = int(r['input']),int(r['output'])
        require(0<=i<n and 0<=j<n and y[j][i] is None, 'FRF port indexing')
        require(abs(float(r['frequency_hz'])-freq)<1e-12, 'FRF frequency')
        y[j][i] = complex(float(r['re']),float(r['im']))
    require(all(z is not None for row in y for z in row),'FRF complete matrix')
    err = max(abs(y[i][j]-expected[i][j]) for i in range(n) for j in range(n))
    scale = max(1.,max(abs(z) for row in expected for z in row))
    require(err < 1e-10*scale, f'complex FRF error: {name}, {freq}: {err}')
    for i in range(n):
        require(y[i][i].real >= -1e-10*scale, 'negative driving point conductance')
        for j in range(n):
            require(abs(y[i][j]-y[j][i])<1e-10*scale,'reciprocity')
    if n==2:
        # Hermitian part PSD for the whole 2x2 port matrix; cross terms can be negative.
        cross = (y[0][1]+y[1][0].conjugate())/2
        require(y[0][0].real*y[1][1].real-abs(cross)**2 >= -1e-10*scale**2,'port passivity')
    return {'fixture':name,'frequency_hz':freq,'max_complex_error':err,
            'trace_sha256':hashlib.sha256(trace.encode()).hexdigest()}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--oracle-self-test',action='store_true')
    args = p.parse_args()
    if not args.oracle_self_test and not all(shutil.which(x) for x in ('cargo','rustc')):
        p.exit(2,'PH2 native qualification requires cargo and rustc; no fallback.\n')
    run = transcription if args.oracle_self_test else lambda c: native(c.args())
    run_frf = frf_transcription if args.oracle_self_test else lambda n,f: native(['frf-'+n,str(f)])
    results, orders = [], {}
    for name in ('coupled','duffing'):
        convergence = [verify(Case(name,dt,round(1/dt)),run(Case(name,dt,round(1/dt))))
                       for dt in (.002,.001,.0005)]
        for key in ('max_q_error_m','max_v_error_m_s'):
            errors = [x[key] for x in convergence]
            observed = [math.log2(a/b) for a,b in zip(errors,errors[1:])]
            require(min(observed)>1.9, f'{name} {key}: {observed}')
            orders[name+'_'+key] = observed
        require(convergence[1]['max_q_error_m']<5e-5, f'{name} L04/accuracy')
        results.extend(convergence)
    for case in [Case('coupled',force=.12),Case('modal',dt=.0005,steps=2000,force=.05),
                 Case('duffing',dt=.0005,steps=2000,amplitude=.025),
                 Case('duffing-damped',force=-.12),Case('duffing-linear',force=.12),
                 Case('duffing',amplitude=0.)]:
        result = verify(case,run(case))
        require(result['max_q_error_m']<1e-4 and result['max_v_error_m_s']<.008,
                f'absolute trajectory tolerance: {case}: {result}')
        results.append(result)
    periods = {r['case']['amplitude']:r['period_s'] for r in results
               if r['case']['name']=='duffing' and r['case']['dt']==.0005}
    require(periods[.025]<.95*periods[.01],'Duffing amplitude-dependent frequency')
    frfs = [verify_frf(name,freq,run_frf(name,freq)) for name in ('coupled','modal')
            for freq in (0.,3.7,4.,4.79,5.123,6.9,7.,12.3,25.)]
    case = Case('coupled',steps=20,force=.12)
    trace = run(case)
    require(trace == run(case),'determinism')
    lines = trace.splitlines()
    # Inject a false work report into one sample. The oracle must detect it.
    cells = lines[2].split(',')
    cells[-4] = str(float(cells[-4]) + .001)
    lines[2] = ','.join(cells)
    try:
        verify(case,'\n'.join(lines)+'\n')
    except AssertionError:
        pass
    else:
        raise AssertionError('corrupt ledger accepted')
    negative = ['corrupt-work','deterministic-replay']
    if not args.oracle_self_test:
        failures = [['coupled','0.1','10','.01','0'],['coupled','.001','10','.1','0'],
                    ['duffing','.001','10','.01','11'],['duffing','.001','10','nan','0'],
                    ['frf-coupled','-1'],['modal','.001','0','.01','0']]
        for f in failures:
            native(f,reject=True)
        negative.extend(failures)
    report = {'status':'checker-self-test' if args.oracle_self_test else 'verified-executed-native',
              'source':'PH0 K01/K03, L04 and proposed Duffing test',
              'physical_validation':'not-performed','cases':results,'orders':orders,
              'frf_cases':frfs,'negative_controls':negative,'python':platform.python_version(),
              'platform':platform.platform()}
    if not args.oracle_self_test:
        report['rustc'] = subprocess.check_output(['rustc','--version'],text=True).strip()
    sources = sorted((ROOT/'crates/mcore-physics').rglob('*.rs'))+[Path(__file__)]
    report['source_sha256'] = {str(x.relative_to(ROOT)):hashlib.sha256(x.read_bytes()).hexdigest()
                               for x in sources}
    print(json.dumps(report,indent=2,allow_nan=False))


if __name__ == '__main__':
    main()
