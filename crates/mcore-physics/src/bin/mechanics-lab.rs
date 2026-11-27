//! PH2 repeatable synthetic fixtures; stdout CSV, stderr diagnostic.
use mcore_physics::diagnostics::StepReport;
use mcore_physics::duffing;
use mcore_physics::mechanics::{Coordinate, Link, Model};
use mcore_physics::oscillator::OperatingEnvelope;
use mcore_physics::units::*;
use std::error::Error;
use std::io::{self, Write};

type LabResult<T> = Result<T, Box<dyn Error>>;

fn envelope() -> LabResult<OperatingEnvelope> {
    Ok(OperatingEnvelope {
        max_displacement: Meters::new(0.05)?,
        max_velocity: MetersPerSecond::new(10.0)?,
        max_force: Newtons::new(10.0)?,
    })
}

fn coordinate(m: f64, k: f64, b: f64) -> LabResult<Coordinate> {
    Ok(Coordinate {
        mass: Kilograms::new(m)?,
        stiffness: NewtonsPerMeter::new(k)?,
        damping: NewtonSecondsPerMeter::new(b)?,
    })
}

fn coupled(dt: Seconds) -> LabResult<Model<2>> {
    let coordinates = [coordinate(0.02, 20.0, 0.0)?, coordinate(0.04, 35.0, 0.0)?];
    let links = [Link {
        a: 0,
        b: 1,
        stiffness: NewtonsPerMeter::new(12.0)?,
        damping: NewtonSecondsPerMeter::new(0.03)?,
    }];
    Ok(Model::prepare(coordinates, &links, envelope()?, dt)?)
}

fn modal(dt: Seconds) -> LabResult<Model<3>> {
    let coordinates = [
        Coordinate::mode(Kilograms::new(0.02)?, Hertz::new(4.0)?, 0.03)?,
        Coordinate::mode(Kilograms::new(0.04)?, Hertz::new(7.0)?, 0.04)?,
        Coordinate::mode(Kilograms::new(0.01)?, Hertz::new(12.3)?, 0.02)?,
    ];
    Ok(Model::prepare(coordinates, &[], envelope()?, dt)?)
}

fn header(out: &mut impl Write, n: usize) -> LabResult<()> {
    write!(out, "step,time_s")?;
    for i in 0..n {
        write!(out, ",q{i}_m,v{i}_m_s")?;
    }
    writeln!(out, ",energy_J,work_J,loss_J,param_work_J,residual_J")?;
    Ok(())
}

fn row(
    out: &mut impl Write,
    n: usize,
    time: f64,
    state: &[(f64, f64)],
    energy: f64,
    report: Option<StepReport>,
) -> LabResult<()> {
    write!(out, "{n},{time:.17e}")?;
    for (q, v) in state {
        write!(out, ",{q:.17e},{v:.17e}")?;
    }
    let (work, loss, param, residual) = report.map_or((0.0, 0.0, 0.0, 0.0), |r| {
        (
            r.input_work.get(),
            r.loss.get(),
            r.parameter_work.get(),
            r.residual.get(),
        )
    });
    writeln!(
        out,
        ",{energy:.17e},{work:.17e},{loss:.17e},{param:.17e},{residual:.17e}"
    )?;
    Ok(())
}

fn linear<const N: usize>(
    model: Model<N>,
    dt: Seconds,
    steps: usize,
    amplitude: f64,
    forces: [Newtons; N],
    out: &mut impl Write,
) -> LabResult<()> {
    let mut q = [Meters::new(0.0)?; N];
    q[0] = Meters::new(amplitude)?;
    let mut state = model.initialize(q, [MetersPerSecond::new(0.0)?; N])?;
    header(out, N)?;
    for n in 0..=steps {
        let report = if n == 0 {
            None
        } else {
            Some(model.step(&mut state, forces)?)
        };
        let values: [(f64, f64); N] =
            std::array::from_fn(|i| (state.displacement[i].get(), state.velocity[i].get()));
        row(
            out,
            n,
            n as f64 * dt.get(),
            &values,
            model.energy(&state)?.get(),
            report,
        )?;
    }
    Ok(())
}

fn nonlinear(
    dt: Seconds,
    steps: usize,
    amplitude: f64,
    force: Newtons,
    damping: f64,
    alpha: f64,
    out: &mut impl Write,
) -> LabResult<()> {
    let config = duffing::Config {
        mass: Kilograms::new(0.02)?,
        damping: NewtonSecondsPerMeter::new(damping)?,
        stiffness: NewtonsPerMeter::new(20.0)?,
        cubic: NewtonsPerCubicMeter::new(alpha)?,
    };
    let model = duffing::Model::prepare(config, envelope()?, dt)?;
    let mut state = model.initialize(Meters::new(amplitude)?, MetersPerSecond::new(0.0)?)?;
    header(out, 1)?;
    for n in 0..=steps {
        let report = if n == 0 {
            None
        } else {
            Some(model.step(&mut state, force)?)
        };
        let values = [(state.displacement.get(), state.velocity.get())];
        row(
            out,
            n,
            n as f64 * dt.get(),
            &values,
            model.energy(&state)?.get(),
            report,
        )?;
    }
    Ok(())
}

fn frf<const N: usize>(model: Model<N>, frequency: Hertz, out: &mut impl Write) -> LabResult<()> {
    writeln!(out, "frequency_hz,input,output,re,im")?;
    for i in 0..N {
        for j in 0..N {
            let mut input = [0.0; N];
            let mut output = [0.0; N];
            input[i] = 1.0;
            output[j] = 1.0;
            let y = model.admittance(frequency, input, output)?;
            writeln!(
                out,
                "{:.17e},{i},{j},{:.17e},{:.17e}",
                frequency.get(),
                y.re,
                y.im
            )?;
        }
    }
    Ok(())
}

fn run() -> LabResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = io::BufWriter::new(io::stdout().lock());
    if args.len() == 2 && (args[0] == "frf-coupled" || args[0] == "frf-modal") {
        let frequency = Hertz::new(args[1].parse()?)?;
        let dt = Seconds::new(0.001)?;
        if args[0] == "frf-coupled" {
            frf(coupled(dt)?, frequency, &mut out)?;
        } else {
            frf(modal(dt)?, frequency, &mut out)?;
        }
        out.flush()?;
        return Ok(());
    }
    if args.len() != 5 {
        return Err("usage: mechanics-lab CASE DT STEPS AMPLITUDE FORCE; or frf-CASE HZ".into());
    }
    let dt = Seconds::new(args[1].parse()?)?;
    let steps: usize = args[2].parse()?;
    if !(1..=1_000_000).contains(&steps) {
        return Err("step count outside 1..=1000000".into());
    }
    let amplitude: f64 = args[3].parse()?;
    let force = Newtons::new(args[4].parse()?)?;
    let zero = Newtons::new(0.0)?;
    match args[0].as_str() {
        "coupled" => linear(coupled(dt)?, dt, steps, amplitude, [force, zero], &mut out)?,
        "modal" => linear(modal(dt)?, dt, steps, amplitude, [force; 3], &mut out)?,
        "duffing" => nonlinear(dt, steps, amplitude, force, 0.0, 20_000.0, &mut out)?,
        "duffing-damped" => nonlinear(dt, steps, amplitude, force, 0.04, 20_000.0, &mut out)?,
        "duffing-linear" => nonlinear(dt, steps, amplitude, force, 0.04, 0.0, &mut out)?,
        _ => return Err("unknown fixture".into()),
    }
    out.flush()?;
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("mechanics-lab: {error}");
        std::process::exit(1);
    }
}
