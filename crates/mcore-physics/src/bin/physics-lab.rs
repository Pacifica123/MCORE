//! Offline, machine-readable experiment driver. Stdout is CSV; errors go to stderr.
use mcore_physics::oscillator::{Config, Model, OperatingEnvelope};
use mcore_physics::units::*;
use std::error::Error;
use std::io::{self, Write};

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 9 || args[0] != "oscillator" {
        return Err("usage: physics-lab oscillator DT STEPS M B K Q0 V0 FORCE".into());
    }
    let value = |i: usize| args[i].parse::<f64>();
    let dt = Seconds::new(value(1)?)?;
    let steps = args[2].parse::<usize>()?;
    if !(1..=1_000_000).contains(&steps) {
        return Err("step count outside 1..=1000000".into());
    }
    let config = Config {
        mass: Kilograms::new(value(3)?)?,
        damping: NewtonSecondsPerMeter::new(value(4)?)?,
        stiffness: NewtonsPerMeter::new(value(5)?)?,
    };
    let envelope = OperatingEnvelope {
        max_displacement: Meters::new(1.0)?,
        max_velocity: MetersPerSecond::new(100.0)?,
        max_force: Newtons::new(100.0)?,
    };
    let model = Model::prepare(config, envelope, dt)?;
    let q0 = Meters::new(value(6)?)?;
    let v0 = MetersPerSecond::new(value(7)?)?;
    let mut state = model.initialize(q0, v0)?;
    let force = Newtons::new(value(8)?)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let header = "step,time_s,q_m,v_m_s,energy_J,work_J,loss_J,param_work_J,residual_J";
    writeln!(out, "{header}")?;
    let obs = model.observe(&state)?;
    writeln!(
        out,
        "0,0,{:.17e},{:.17e},{:.17e},0,0,0,0",
        obs.displacement.get(),
        obs.velocity.get(),
        model.energy(&state)?.get()
    )?;
    for n in 1..=steps {
        let report = model.step(&mut state, force)?;
        let obs = model.observe(&state)?;
        writeln!(
            out,
            "{n},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e},{:.17e}",
            n as f64 * dt.get(),
            obs.displacement.get(),
            obs.velocity.get(),
            report.energy_after.get(),
            report.input_work.get(),
            report.loss.get(),
            report.parameter_work.get(),
            report.residual.get()
        )?;
    }
    out.flush()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("physics-lab: {error}");
        std::process::exit(1);
    }
}
