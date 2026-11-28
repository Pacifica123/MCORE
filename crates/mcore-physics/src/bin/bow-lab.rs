//! PH7 deterministic control experiments; CSV in SI units, no audio synthesis.
use mcore_physics::{bowed, coupling, mechanics, oscillator::OperatingEnvelope, string, units::*};
use std::{
    error::Error,
    io::{self, Write},
};
type LabResult<T> = Result<T, Box<dyn Error>>;

fn run<const N: usize>(
    model: bowed::Model<N>,
    n: usize,
    dt: f64,
    steps: usize,
    tension: f64,
    gesture: &str,
) -> LabResult<()> {
    let mut state = model.rest();
    let mut out = io::BufWriter::new(io::stdout().lock());
    writeln!(
        out,
        "step,time_s,position_m,speed_m_s,normal_N,mode,force_N,velocity_m_s,relative_m_s,bridge_N,body_velocity_m_s,energy_J,source_work_J,friction_loss_J,resonator_loss_J,residual_J"
    )?;
    for i in 0..steps {
        let t = i as f64 * dt;
        let (beta, speed, normal) = match gesture {
            "hold" => (0.12, 0.1 * (t / 0.025).min(1.0), 0.4),
            "sweep" => (
                0.12 + 0.18 * (1.0 - (2.0 * t / 0.12 - 1.0).abs()).clamp(0.0, 1.0),
                0.1 * (t / 0.025).min(1.0),
                0.4,
            ),
            "long-sweep" => {
                let beta = 0.12 + 0.18 * (1.0 - (2.0 * t / 1.2 - 1.0).abs()).clamp(0.0, 1.0);
                let gate = (t / 0.025).min(1.0) * ((1.2 - t) / 0.025).clamp(0.0, 1.0);
                (beta, 0.1, 0.4 * gate)
            }
            "repeat" | "repeat-slow" => {
                let period = if gesture == "repeat" { 0.03 } else { 0.06 };
                let j = (t / period).floor() as usize;
                let local = t - j as f64 * period;
                let gate = (local / 0.002).min(1.0) * ((0.018 - local) / 0.002).clamp(0.0, 1.0);
                (0.12, if j % 2 == 0 { 0.1 } else { -0.1 }, 0.4 * gate)
            }
            _ => return Err("unknown gesture".into()),
        };
        let position = 0.33 * beta;
        let r = model.step(
            &mut state,
            bowed::Drive {
                position: Meters::new(position)?,
                speed: MetersPerSecond::new(speed)?,
                normal: Newtons::new(normal)?,
            },
        )?;
        let mode = match r.contact.mode {
            bowed::Mode::Detached => 0,
            bowed::Mode::Stick => 1,
            bowed::Mode::Slip => 2,
        };
        let bridge = tension * state.string().displacement()[1] / (0.33 / n as f64);
        writeln!(
            out,
            "{},{:.17e},{:.17e},{:.17e},{:.17e},{},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e}",
            i + 1,
            t,
            position,
            speed,
            normal,
            mode,
            r.contact.force.get(),
            r.contact.velocity.get(),
            r.contact.relative.get(),
            bridge,
            r.body_velocity.map_or(0.0, MetersPerSecond::get),
            r.total.energy_after.get(),
            r.total.input_work.get(),
            r.friction_loss.get(),
            r.resonator.loss.get(),
            r.total.residual.get()
        )?;
    }
    out.flush()?;
    Ok(())
}
fn main() -> LabResult<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 10 {
        return Err("usage: bow-lab rigid|loaded N dt steps mu_static mu_dynamic transition_m_s sigma1 frequency_Hz hold|sweep|long-sweep|repeat|repeat-slow".into());
    }
    let n: usize = a[1].parse()?;
    let dt: f64 = a[2].parse()?;
    let steps: usize = a[3].parse()?;
    let ms: f64 = a[4].parse()?;
    let md: f64 = a[5].parse()?;
    let transition: f64 = a[6].parse()?;
    let sigma1: f64 = a[7].parse()?;
    let freq: f64 = a[8].parse()?;
    if !(8..=256).contains(&n) || steps == 0 || steps > 200000 || steps.saturating_mul(n) > 20000000
    {
        return Err("invalid experiment size".into());
    }
    let tension = string::tension_for_fundamental(
        Meters::new(0.33)?,
        KilogramsPerMeter::new(0.0005)?,
        NewtonMetersSquared::new(0.0)?,
        Hertz::new(freq)?,
    )?
    .get();
    let s = string::Model::prepare(string::Config {
        length: Meters::new(0.33)?,
        density: KilogramsPerMeter::new(0.0005)?,
        tension: Newtons::new(tension)?,
        rigidity: NewtonMetersSquared::new(0.0)?,
        sigma0: PerSecond::new(2.0)?,
        sigma1: SquareMetersPerSecond::new(sigma1)?,
        left: string::Boundary::Pinned,
        right: string::Boundary::Pinned,
        intervals: n,
        dt: Seconds::new(dt)?,
        max_displacement: Meters::new(0.03)?,
        max_velocity: MetersPerSecond::new(30.0)?,
        max_force: Newtons::new(5.0)?,
        max_slope: 0.25,
    })?;
    let law = bowed::Friction::new(ms, md, MetersPerSecond::new(transition)?)?;
    match a[0].as_str() {
        "rigid" => run(bowed::Model::rigid(s, law)?, n, dt, steps, tension, &a[9]),
        "loaded" => {
            let body = mechanics::Model::prepare(
                [mechanics::Coordinate::mode(
                    Kilograms::new(0.005)?,
                    Hertz::new(270.0)?,
                    0.035,
                )?],
                &[],
                OperatingEnvelope {
                    max_displacement: Meters::new(0.03)?,
                    max_velocity: MetersPerSecond::new(30.0)?,
                    max_force: Newtons::new(5.0)?,
                },
                Seconds::new(dt)?,
            )?;
            let link = coupling::Link {
                position: Meters::new(0.33 * 0.10)?,
                body_weights: [1.0],
                stiffness: NewtonsPerMeter::new(180.0)?,
                damping: NewtonSecondsPerMeter::new(0.04)?,
                radiation_resistance: NewtonSecondsPerMeter::new(0.02)?,
            };
            run(
                bowed::Model::loaded(s, body, link, law)?,
                n,
                dt,
                steps,
                tension,
                &a[9],
            )
        }
        _ => Err("unknown resonator".into()),
    }
}
