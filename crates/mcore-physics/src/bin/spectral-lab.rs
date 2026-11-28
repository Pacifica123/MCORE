//! PH9-A: integer-frame TSV -> float32 RIFF WAV, no implicit gain or clipping.
use mcore_physics::spectral::{Knot, render};
use std::{
    error::Error,
    fs,
    io::{BufWriter, Write},
};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 4 {
        return Err("usage: spectral-lab rate frames trajectory.tsv output.wav".into());
    }
    let rate: u32 = args[0].parse()?;
    let frames: usize = args[1].parse()?;
    let input = fs::read_to_string(&args[2])?;
    let mut knots = Vec::new();
    for line in input.lines() {
        let mut fields = line.split('\t');
        let frame = fields.next().ok_or("missing frame")?.parse()?;
        let hz = fields.next().ok_or("missing frequency")?.parse()?;
        let amplitudes = fields
            .map(str::parse::<f64>)
            .collect::<Result<Vec<_>, _>>()?;
        knots.push(Knot {
            frame,
            hz,
            amplitudes,
        });
    }
    let samples = render(rate, frames, &knots)?;
    let bytes = u32::try_from(samples.len() * 4)?;
    let mut out = BufWriter::new(fs::File::create(&args[3])?);
    out.write_all(b"RIFF")?;
    out.write_all(&(48 + bytes).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16_u32.to_le_bytes())?;
    out.write_all(&3_u16.to_le_bytes())?;
    out.write_all(&1_u16.to_le_bytes())?;
    out.write_all(&rate.to_le_bytes())?;
    out.write_all(&(rate * 4).to_le_bytes())?;
    out.write_all(&4_u16.to_le_bytes())?;
    out.write_all(&32_u16.to_le_bytes())?;
    out.write_all(b"fact")?;
    out.write_all(&4_u32.to_le_bytes())?;
    out.write_all(&(frames as u32).to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&bytes.to_le_bytes())?;
    for x in samples {
        out.write_all(&x.to_le_bytes())?;
    }
    out.flush()?;
    Ok(())
}
