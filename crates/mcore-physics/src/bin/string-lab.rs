//! PH3 reproducible grid experiments. Stdout CSV, stderr failures.
use mcore_physics::string::{Boundary, Config, Model, PointForce, tension_for_fundamental};
use mcore_physics::units::*;
use std::error::Error;
use std::f64::consts::PI;
use std::io::{self, Write};

type LabResult<T> = Result<T, Box<dyn Error>>;

fn main() -> LabResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 9 {
        return Err(
            "usage: string-lab CASE N dt steps mode amplitude_m force_N position_ratio force_Hz"
                .into(),
        );
    }
    let case = args[0].as_str();
    let n: usize = args[1].parse()?;
    let dt: f64 = args[2].parse()?;
    let steps: usize = args[3].parse()?;
    let mode: usize = args[4].parse()?;
    let amplitude: f64 = args[5].parse()?;
    let force: f64 = args[6].parse()?;
    let pos: f64 = args[7].parse()?;
    let drive: f64 = args[8].parse()?;
    if steps > 100_000
        || n > 2048
        || steps.saturating_mul(n + 1) > 4_000_000
        || !amplitude.is_finite()
        || !force.is_finite()
        || !pos.is_finite()
        || !drive.is_finite()
        || drive < 0.0
        || !(0.0..=1.0).contains(&pos)
        || mode >= n
    {
        return Err("invalid experiment envelope".into());
    }
    let length = Meters::new(0.65)?;
    let density = KilogramsPerMeter::new(0.004)?;
    let mut tension = Newtons::new(20.0)?;
    let mut ei = 0.0;
    let mut s0 = 0.0;
    let mut s1 = 0.0;
    let mut left = Boundary::Pinned;
    let mut right = Boundary::Pinned;
    match case {
        "flex" | "pulse" => {}
        "stiff" => ei = 0.0005,
        "bar" => {
            ei = 0.0005;
            tension = Newtons::new(0.0)?;
        }
        "damped" => {
            ei = 0.0005;
            s0 = 1.3;
            s1 = 0.002;
        }
        "free" => {
            left = Boundary::Free;
            right = Boundary::Free;
            s0 = 0.5;
            s1 = 0.002;
        }
        "mixed" => {
            right = Boundary::Free;
            s1 = 0.002;
        }
        "micro" => {
            ei = 0.0005;
            tension = tension_for_fundamental(
                length,
                density,
                NewtonMetersSquared::new(ei)?,
                Hertz::new(55.0 * 2.0_f64.powf(3.0 / 19.0))?,
            )?;
        }
        "pluck" => {
            ei = 0.0005;
            s0 = 1.3;
            s1 = 0.002;
        }
        _ => return Err("unknown case".into()),
    }
    if (mode == 0 && case != "free" && case != "mixed" && case != "pluck")
        || (case == "pluck" && (pos <= 0.0 || pos >= 1.0))
    {
        return Err("invalid initial shape".into());
    }
    let config = Config {
        length,
        density,
        tension,
        rigidity: NewtonMetersSquared::new(ei)?,
        sigma0: PerSecond::new(s0)?,
        sigma1: SquareMetersPerSecond::new(s1)?,
        left,
        right,
        intervals: n,
        dt: Seconds::new(dt)?,
        max_displacement: Meters::new(0.05)?,
        max_velocity: MetersPerSecond::new(100.0)?,
        max_force: Newtons::new(10.0)?,
        max_slope: 0.2,
    };
    let model = Model::prepare(config)?;
    let initial: Vec<f64> = (0..=n)
        .map(|i| {
            let x = i as f64 / n as f64;
            if (i == 0 && left == Boundary::Pinned) || (i == n && right == Boundary::Pinned) {
                return 0.0;
            }
            let shape = match case {
                "free" => (mode as f64 * PI * x).cos(),
                "mixed" => ((mode as f64 + 0.5) * PI * x).sin(),
                "pulse" => {
                    let z = (x - 0.3) / 0.12;
                    if z.abs() < 1.0 {
                        (0.5 * PI * z).cos().powi(4)
                    } else {
                        0.0
                    }
                }
                "pluck" => {
                    if x <= pos {
                        x / pos
                    } else {
                        (1.0 - x) / (1.0 - pos)
                    }
                }
                _ => (mode as f64 * PI * x).sin(),
            };
            amplitude * shape
        })
        .collect();
    let force_at = |time: f64| -> LabResult<PointForce> {
        Ok(PointForce {
            position: Meters::new(pos * length.get())?,
            force: Newtons::new(force * (2.0 * PI * drive * time).cos())?,
        })
    };
    let mut state = model.initialize(&initial, &vec![0.0; n + 1], &[force_at(0.0)?])?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    write!(
        out,
        "step,time_s,force_N,pickup_m,pickup_half_v_m_s,energy_J,work_J,loss_J,param_work_J,residual_J"
    )?;
    for i in 0..=n {
        write!(out, ",q{i}_m,prev{i}_m")?;
    }
    writeln!(out)?;
    for i in 0..=steps {
        let input = force_at(i.saturating_sub(1) as f64 * dt)?;
        let report = if i == 0 {
            None
        } else {
            Some(model.step(&mut state, &[input])?)
        };
        let (q, v) = model.observe(&state, input.position)?;
        let (w, d, p, r) = report.map_or((0.0, 0.0, 0.0, 0.0), |r| {
            (
                r.input_work.get(),
                r.loss.get(),
                r.parameter_work.get(),
                r.residual.get(),
            )
        });
        let time = i as f64 * dt;
        let f = input.force.get();
        let energy = model.energy(&state)?.get();
        let (q, v) = (q.get(), v.get());
        writeln_prefix(&mut out, i, &[time, f, q, v, energy, w, d, p, r], &state)?;
    }
    out.flush()?;
    Ok(())
}

fn writeln_prefix(
    out: &mut impl Write,
    i: usize,
    values: &[f64],
    state: &mcore_physics::string::State,
) -> LabResult<()> {
    write!(out, "{i}")?;
    for value in values {
        write!(out, ",{value:.17e}")?;
    }
    for (q, p) in state
        .displacement()
        .iter()
        .zip(state.previous_displacement())
    {
        write!(out, ",{q:.17e},{p:.17e}")?;
    }
    writeln!(out)?;
    Ok(())
}
