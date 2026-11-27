#!/usr/bin/env python3
"""PH1 qualification: native CSV versus analytic solution and independent work ledger.

Default requires Cargo; --oracle-self-test exercises the checker using a Python
2x2 midpoint transcription, NEVER certifies the Rust implementation.
No third-party Python dependencies. Stdout is a reproducible JSON report.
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
from dataclasses import asdict, dataclass, replace
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FIELDS = "step,time_s,q_m,v_m_s,energy_J,work_J,loss_J,param_work_J,residual_J".split(",")
MODEL_VERSION = "ph1-oscillator-v1"
SOLVER_VERSION = "implicit-midpoint-v1"


@dataclass(frozen=True)
class Case:
    name: str
    dt: float = 0.001
    steps: int = 1000
    m: float = 0.02
    b: float = 0.04
    k: float = 20.0
    q0: float = 0.01
    v0: float = 0.0
    force: float = 0.0

    def args(self):
        return ["oscillator", *map(str, (self.dt, self.steps, self.m, self.b,
                                         self.k, self.q0, self.v0, self.force))]


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def exact(c, t):
    equilibrium = c.force / c.k
    a = c.q0 - equilibrium
    g = c.b / (2 * c.m)
    discriminant = c.k / c.m - g * g
    if abs(discriminant) < 1e-10:
        d = c.v0 + g * a
        z = a + d * t
        dz = d
        e = math.exp(-g * t)
        return equilibrium + e * z, e * (dz - g * z)
    if discriminant > 0:
        w = math.sqrt(discriminant)
        d = (c.v0 + g * a) / w
        z = a * math.cos(w * t) + d * math.sin(w * t)
        dz = w * (-a * math.sin(w * t) + d * math.cos(w * t))
        e = math.exp(-g * t)
        return equilibrium + e * z, e * (dz - g * z)
    r = math.sqrt(-discriminant)
    r1, r2 = -g + r, -g - r
    a1 = (c.v0 - r2 * a) / (r1 - r2)
    a2 = a - a1
    z1, z2 = a1 * math.exp(r1 * t), a2 * math.exp(r2 * t)
    return equilibrium + z1 + z2, r1 * z1 + r2 * z2


def energy(c, q, v):
    return 0.5 * c.m * v * v + 0.5 * c.k * q * q


def midpoint_transcription(c):
    """Independent 2x2 linear system solve; checker self-test only."""
    out = io.StringIO()
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(FIELDS)
    q, v = c.q0, c.v0
    e = energy(c, q, v)
    writer.writerow([0, 0, q, v, e, 0, 0, 0, 0])
    h = c.dt / 2
    a, b, d, e_matrix = 1, -h, h * c.k / c.m, 1 + h * c.b / c.m
    det = a * e_matrix - b * d
    for i in range(1, c.steps + 1):
        rhs1 = q + h * v
        rhs2 = v - h * (c.k * q + c.b * v) / c.m + c.dt * c.force / c.m
        nq = (e_matrix * rhs1 - b * rhs2) / det
        nv = (a * rhs2 - d * rhs1) / det
        flow = (nv + v) / 2
        work = c.dt * c.force * flow
        loss = c.dt * c.b * flow * flow
        ne = energy(c, nq, nv)
        writer.writerow([i, i * c.dt, nq, nv, ne, work, loss, 0, ne - e - work + loss])
        q, v, e = nq, nv, ne
    return out.getvalue()


def native(c):
    return subprocess.check_output(
        ["cargo", "run", "--locked", "--quiet", "-p", "mcore-physics", "--bin",
         "physics-lab", "--", *c.args()], cwd=ROOT, text=True, timeout=120,
    )


def verify(c, trace):
    reader = csv.DictReader(io.StringIO(trace))
    require(reader.fieldnames == FIELDS, "CSV schema mismatch")
    rows = list(reader)
    require(len(rows) == c.steps + 1, f"{c.name}: truncated/extra trace")
    scale = max(energy(c, c.q0, c.v0), abs(c.force) * max(abs(c.q0), abs(c.force / c.k)), 1e-12)
    step_tol = 2e-12 * scale + 1e-16
    q_error = v_error = max_step_defect = 0.0
    works, losses = [], []
    last = None
    for i, row in enumerate(rows):
        require(None not in row and all(value is not None for value in row.values()), "bad row")
        require(int(row["step"]) == i, "step index mismatch")
        values = [float(row[key]) for key in FIELDS[1:]]
        require(all(math.isfinite(x) for x in values), "nonfinite trace")
        t, q, v, e, work, loss, parameter, residual = values
        require(abs(t - i * c.dt) <= 1e-12, "time mismatch")
        eq, ev = exact(c, i * c.dt)
        q_error = max(q_error, abs(q - eq))
        v_error = max(v_error, abs(v - ev))
        require(abs(e - energy(c, q, v)) <= step_tol, "storage mismatch")
        require(e >= 0 and loss >= 0 and parameter == 0, "invalid ledger terms")
        if last is None:
            require(q == c.q0 and v == c.v0, "initial condition mismatch")
            require(work == loss == residual == 0, "initial ledger mismatch")
            e0 = e
        else:
            pq, pv, pe = last
            mid = (pv + v) / 2
            expected_work = c.force * mid * c.dt
            expected_loss = c.b * mid * mid * c.dt
            require(abs(work - expected_work) <= step_tol, "port work mismatch")
            require(abs(loss - expected_loss) <= step_tol, "damping loss mismatch")
            defect = e - pe - expected_work + expected_loss
            require(abs(defect - residual) <= step_tol, "reported residual mismatch")
            require(abs(defect) <= step_tol, "step energy defect")
            require(abs(q - pq - c.dt * mid) <= 1e-12, "kinematic defect")
            momentum = c.m * (v - pv) - c.dt * (c.force - c.b * mid - c.k * (q + pq) / 2)
            require(abs(momentum) <= 1e-12, "dynamic defect")
            max_step_defect = max(max_step_defect, abs(defect))
            works.append(work)
            losses.append(loss)
        last = q, v, e
    total_work, total_loss = math.fsum(works), math.fsum(losses)
    normalized = abs(e - e0 - total_work + total_loss) / max(e0 + math.fsum(map(abs, works)), 1e-20)
    require(normalized < 1e-9, f"{c.name}: cumulative balance {normalized}")
    return {"case": asdict(c), "max_q_error_m": q_error, "max_v_error_m_s": v_error,
            "max_step_defect_J": max_step_defect, "relative_energy_balance": normalized,
            "input_work_J": total_work, "loss_J": total_loss, "energy_final_J": e,
            "trace_sha256": hashlib.sha256(trace.encode()).hexdigest()}


def negative_controls(run, case, trace):
    # Actual forward Euler growth for the PH0 L01 conservative negative witness.
    q, v, dt = 0.01, 0.0, 0.01
    c = replace(case, b=0.0)
    start = energy(c, q, v)
    for _ in range(100):
        q, v = q + dt * v, v - dt * c.k / c.m * q
    gain = math.sqrt(energy(c, q, v) / start)
    require(gain > 10, "forward Euler negative control failed")
    # Corrupt the trace, including a forged energy ledger field.
    lines = trace.splitlines()
    row = lines[2].split(",")
    row[5] = "0.123"
    lines[2] = ",".join(row)
    try:
        verify(case, "\n".join(lines))
    except AssertionError:
        pass
    else:
        raise AssertionError("checker accepted corrupt work")
    require(run(case) == trace, "same executable/config produced different trace")
    return {"forward_euler_amplitude_gain": gain, "corrupt_work_rejected": True,
            "repeat_byte_identical": True}


def qualification(run):
    convergence = [Case("L01", dt=dt, steps=round(1 / dt)) for dt in (0.004, 0.002, 0.001)]
    results = [verify(c, run(c)) for c in convergence]
    orders = {}
    for key in ("max_q_error_m", "max_v_error_m_s"):
        errors = [r[key] for r in results]
        orders[key] = [math.log2(a / b) for a, b in zip(errors, errors[1:])]
        require(min(orders[key]) > 1.9, f"L01 convergence failed: {orders}")
    require(results[-1]["max_q_error_m"] < 3e-5, "L01 absolute displacement error")
    require(results[-1]["max_v_error_m_s"] < 1e-3, "L01 absolute velocity error")
    cases = [Case("conservative", b=0), Case("driven", force=0.12, v0=0.1),
             Case("negative-force", force=-0.12, v0=-0.1),
             Case("critical", b=2 * math.sqrt(0.02 * 20)), Case("overdamped", b=2.0),
             Case("rest", q0=0), Case("equilibrium", q0=0.006, force=0.12)]
    for case in cases:
        result = verify(case, run(case))
        require(result["max_q_error_m"] < 5e-5, f"{case.name}: q accuracy")
        require(result["max_v_error_m_s"] < 2e-3, f"{case.name}: v accuracy")
        if case.name in ("rest", "equilibrium"):
            require(result["max_q_error_m"] < 1e-12 and result["max_v_error_m_s"] < 1e-12,
                    f"{case.name}: equilibrium not preserved")
        results.append(result)
    negative = negative_controls(run, cases[1], run(cases[1]))
    return {"cases": results, "orders": orders, "negative_controls": negative}


def reject_native_inputs():
    failures = [replace(Case("nan"), q0=float("nan")), replace(Case("mass"), m=0),
                replace(Case("negative-loss"), b=-1), replace(Case("dt"), dt=0.1),
                replace(Case("force"), force=101), replace(Case("initial"), q0=2)]
    for case in failures:
        result = subprocess.run(
            ["cargo", "run", "--locked", "--quiet", "-p", "mcore-physics", "--bin",
             "physics-lab", "--", *case.args()], cwd=ROOT, capture_output=True,
            text=True, timeout=120,
        )
        require(result.returncode != 0 and "physics-lab:" in result.stderr,
                f"{case.name}: native did not report domain failure")
    return [c.name for c in failures]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oracle-self-test", action="store_true")
    args = parser.parse_args()
    if not args.oracle_self_test and not all(shutil.which(tool) for tool in ("cargo", "rustc")):
        parser.exit(2, "PH1 native qualification requires cargo and rustc; no fallback.\n")
    run = midpoint_transcription if args.oracle_self_test else native
    result = qualification(run)
    result.update({"model": MODEL_VERSION, "solver": SOLVER_VERSION, "precision": "f64",
                   "source": "PH0 K00/K03/K09, L01 (adapted integrator)",
                   "status": "checker-self-test" if args.oracle_self_test else "verified-executed-native",
                   "physical_validation": "not-performed", "seed": None,
                   "platform": platform.platform(), "python": platform.python_version()})
    if not args.oracle_self_test:
        result["invalid_native_inputs"] = reject_native_inputs()
        result["rustc"] = subprocess.check_output(["rustc", "--version", "--verbose"], text=True).strip()
        result["cargo"] = subprocess.check_output(["cargo", "--version"], text=True).strip()
    files = sorted((ROOT / "crates/mcore-physics").rglob("*.rs")) + [
        ROOT / "crates/mcore-physics/Cargo.toml", ROOT / "Cargo.lock", Path(__file__)
    ]
    result["source_sha256"] = {str(p.relative_to(ROOT)): hashlib.sha256(p.read_bytes()).hexdigest()
                               for p in files}
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
