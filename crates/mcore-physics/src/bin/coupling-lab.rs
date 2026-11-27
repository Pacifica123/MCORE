//! PH4 reference experiments. Numeric CSV only; invalid experiments fail.
use mcore_physics::{
    coupling, mechanics, oscillator::OperatingEnvelope, radiation, string, units::*,
};
use std::f64::consts::PI;
use std::{
    error::Error,
    io::{self, Write},
};

type LabResult<T> = Result<T, Box<dyn Error>>;
fn main() -> LabResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("radiation") {
        if args.len() != 3 {
            return Err("usage: coupling-lab radiation radius_m dt".into());
        }
        let r: f64 = args[1].parse()?;
        let dt: f64 = args[2].parse()?;
        let q: Vec<_> = (0..=500)
            .map(|i| CubicMetersPerSecond::new(0.00001 * (2.0 * PI * 120.0 * i as f64 * dt).sin()))
            .collect::<Result<_, _>>()?;
        let p = radiation::monopole(
            &q,
            Seconds::new(dt)?,
            Meters::new(r)?,
            KilogramsPerCubicMeter::new(1.2)?,
            MetersPerSecond::new(340.0)?,
        )?;
        println!("time_s,pressure_Pa");
        for (i, p) in p.iter().enumerate() {
            println!("{:.17e},{:.17e}", (i as f64 + 0.5) * dt, p.get());
        }
        return Ok(());
    }
    if args.len() != 8 {
        return Err(
            "usage: coupling-lab flex|stiff N dt steps link_k link_c radiation_r both|string|body"
                .into(),
        );
    }
    let stiff = match args[0].as_str() {
        "flex" => false,
        "stiff" => true,
        _ => return Err("unknown case".into()),
    };
    let n: usize = args[1].parse()?;
    let dt: f64 = args[2].parse()?;
    let steps: usize = args[3].parse()?;
    let k: f64 = args[4].parse()?;
    let c: f64 = args[5].parse()?;
    let r: f64 = args[6].parse()?;
    let drive = args[7].as_str();
    if !matches!(drive, "both" | "string" | "body") {
        return Err("unknown drive".into());
    }
    let contact = if stiff { 0.65 * 0.783 } else { 0.65 };
    let input_pos = if drive == "both" {
        0.65 * 0.313
    } else {
        contact
    };
    if !(4..=256).contains(&n) || steps > 50000 || steps.saturating_mul(n + 1) > 2000000 {
        return Err("invalid experiment size".into());
    }
    let sm = string::Model::prepare(string::Config {
        length: Meters::new(0.65)?,
        density: KilogramsPerMeter::new(0.004)?,
        tension: Newtons::new(20.0)?,
        rigidity: NewtonMetersSquared::new(if stiff { 0.0005 } else { 0.0 })?,
        sigma0: PerSecond::new(1.3)?,
        sigma1: SquareMetersPerSecond::new(0.002)?,
        left: string::Boundary::Pinned,
        right: if stiff {
            string::Boundary::Pinned
        } else {
            string::Boundary::Free
        },
        intervals: n,
        dt: Seconds::new(dt)?,
        max_displacement: Meters::new(0.05)?,
        max_velocity: MetersPerSecond::new(100.0)?,
        max_force: Newtons::new(10.0)?,
        max_slope: 0.2,
    })?;
    let bm = mechanics::Model::prepare(
        [
            mechanics::Coordinate::mode(Kilograms::new(0.012)?, Hertz::new(82.0)?, 0.015)?,
            mechanics::Coordinate::mode(Kilograms::new(0.018)?, Hertz::new(137.0)?, 0.025)?,
        ],
        &[],
        OperatingEnvelope {
            max_displacement: Meters::new(0.05)?,
            max_velocity: MetersPerSecond::new(100.0)?,
            max_force: Newtons::new(10.0)?,
        },
        Seconds::new(dt)?,
    )?;
    let q = vec![0.0; n + 1];
    let ss = sm.initialize(&q, &q, &[])?;
    let bs = bm.initialize([Meters::new(0.0)?; 2], [MetersPerSecond::new(0.0)?; 2])?;
    let model = coupling::Model::prepare(
        sm,
        bm,
        coupling::Link {
            position: Meters::new(contact)?,
            body_weights: [1.0, -0.6],
            stiffness: NewtonsPerMeter::new(k)?,
            damping: NewtonSecondsPerMeter::new(c)?,
            radiation_resistance: NewtonSecondsPerMeter::new(r)?,
        },
    )?;
    let mut state = model.initialize(ss, bs)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    write!(
        out,
        "step,time_s,external_string_N,external_body_N,link_force_N,vs_m_s,vb_m_s,energy_J,work_J,loss_J,residual_J,string_work_J,body_work_J,link_energy_J,link_loss_J,radiation_loss_J,interface_residual_J,bq0_m,bq1_m,bv0_m_s,bv1_m_s"
    )?;
    for i in 0..=n {
        write!(out, ",q{i}_m,prev{i}_m")?;
    }
    writeln!(out)?;
    for i in 0..=steps {
        let t = i.saturating_sub(1) as f64 * dt;
        let fs = if i == 0 || drive == "body" {
            0.0
        } else {
            0.015 * (2.0 * PI * 63.0 * t).sin()
        };
        let fb = if i == 0 || drive == "string" {
            0.0
        } else if drive == "body" {
            0.015 * (2.0 * PI * 63.0 * t).sin()
        } else {
            0.025 * (2.0 * PI * 91.0 * t).sin()
        };
        let report = if i == 0 {
            None
        } else {
            Some(model.step(
                &mut state,
                &[string::PointForce {
                    position: Meters::new(input_pos)?,
                    force: Newtons::new(fs)?,
                }],
                [Newtons::new(fb)?, Newtons::new(-0.6 * fb)?],
            )?)
        };
        let b = state.body();
        let values = report.map_or([0.0; 11], |r| {
            [
                r.link_force.get(),
                r.string_velocity.get(),
                r.body_velocity.get(),
                r.total.input_work.get(),
                r.total.loss.get(),
                r.total.residual.get(),
                r.string.input_work.get(),
                r.body.input_work.get(),
                r.link_energy_after.get(),
                r.link_loss.get(),
                r.radiation_loss.get(),
            ]
        });
        write!(out, "{i},{:.17e},{fs:.17e},{fb:.17e}", i as f64 * dt)?;
        for x in [
            values[0],
            values[1],
            values[2],
            model.energy(&state)?.get(),
            values[3],
            values[4],
            values[5],
            values[6],
            values[7],
            values[8],
            values[9],
            values[10],
            report.map_or(0.0, |r| r.interface_residual.get()),
            b.displacement[0].get(),
            b.displacement[1].get(),
            b.velocity[0].get(),
            b.velocity[1].get(),
        ] {
            write!(out, ",{x:.17e}")?;
        }
        for (q, p) in state
            .string()
            .displacement()
            .iter()
            .zip(state.string().previous_displacement())
        {
            write!(out, ",{q:.17e},{p:.17e}")?;
        }
        writeln!(out)?;
    }
    out.flush()?;
    Ok(())
}
