//! Fixed-size feed-forward graph runtime. All mutable state belongs to the voice.
use crate::pulse::PulseVoice;
use mcore_domain::{DspNode, GraphSpec, MAX_DSP_NODES};
use std::f64::consts::TAU;
#[derive(Clone, Copy, Debug)]
pub(crate) struct GraphVoice {
    spec: GraphSpec,
    pulses: [Option<PulseVoice>; MAX_DSP_NODES],
    state: [[f64; 2]; MAX_DSP_NODES],
    sample_rate: f64,
    pitch: f64,
    elapsed: f64,
    duration: f64,
    seed: u64,
}
impl GraphVoice {
    pub(crate) fn new(
        spec: GraphSpec,
        sample_rate: f64,
        pitch: f64,
        elapsed: f64,
        duration: f64,
        seed: u64,
    ) -> Self {
        let mut pulses = [None; MAX_DSP_NODES];
        for (index, node) in spec.nodes().iter().enumerate() {
            if let DspNode::Pulse(p) = node {
                pulses[index] = Some(PulseVoice::new(*p, sample_rate, elapsed, duration));
            }
        }
        Self {
            spec,
            pulses,
            state: [[0.0; 2]; MAX_DSP_NODES],
            sample_rate,
            pitch,
            elapsed,
            duration: duration.max(1.0),
            seed,
        }
    }
    pub(crate) fn next(&mut self) -> f32 {
        let progress = self.elapsed / self.duration;
        let mut output = [0.0; MAX_DSP_NODES];
        let taper = |hz: f64| ((0.45 - hz / self.sample_rate) / 0.05).clamp(0.0, 1.0);
        let cap = |hz: f64| hz.min(0.45 * self.sample_rate);
        for (i, node) in self.spec.nodes().iter().enumerate() {
            let value = match *node {
                DspNode::Pitch => {
                    (TAU * (self.pitch * self.elapsed / self.sample_rate).rem_euclid(1.0)).sin()
                        * taper(self.pitch)
                }
                DspNode::Sine(rate) => {
                    (TAU * (rate.integral(progress) * self.duration / self.sample_rate)
                        .rem_euclid(1.0))
                    .sin()
                        * taper(rate.at(progress))
                }
                DspNode::Pulse(_) => {
                    f64::from(self.pulses[i].as_mut().expect("prepared pulse").next())
                }
                DspNode::Noise => {
                    let mut x = self
                        .seed
                        .wrapping_add(self.elapsed as u64)
                        .wrapping_add((i as u64).wrapping_mul(0x9e3779b97f4a7c15));
                    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
                    x ^= x >> 31;
                    (x >> 11) as f64 / (1_u64 << 53) as f64 * 2.0 - 1.0
                }
                DspNode::Gain { input, amount } => output[usize::from(input)] * amount.at(progress),
                DspNode::Mix { a, b } => (output[usize::from(a)] + output[usize::from(b)]) * 0.5,
                DspNode::Multiply { a, b } => output[usize::from(a)] * output[usize::from(b)],
                DspNode::Lowpass { input, cutoff } | DspNode::Highpass { input, cutoff } => {
                    let x = output[usize::from(input)];
                    let alpha = 1.0 - (-TAU * cap(cutoff.at(progress)) / self.sample_rate).exp();
                    self.state[i][0] += alpha * (x - self.state[i][0]);
                    if matches!(node, DspNode::Highpass { .. }) {
                        (x - self.state[i][0]) * 0.5
                    } else {
                        self.state[i][0]
                    }
                }
                DspNode::Resonator {
                    input,
                    frequency,
                    decay_ms,
                } => {
                    let x = output[usize::from(input)];
                    let r =
                        (-1000.0 * 1000_f64.ln() / (f64::from(decay_ms) * self.sample_rate)).exp();
                    let (sin, cos) =
                        (TAU * cap(frequency.at(progress)) / self.sample_rate).sin_cos();
                    let [re, im] = self.state[i];
                    self.state[i] = [
                        r * (cos * re - sin * im) + (1.0 - r) * x,
                        r * (sin * re + cos * im),
                    ];
                    self.state[i][0]
                }
                DspNode::Saturate { input, drive } => {
                    (output[usize::from(input)] * drive.at(progress)).tanh()
                }
            };
            output[i] = value;
        }
        let edge = (self.elapsed / (0.002 * self.sample_rate))
            .min((self.duration - self.elapsed) / (0.002 * self.sample_rate))
            .clamp(0.0, 1.0);
        self.elapsed += 1.0;
        (output[self.spec.nodes().len() - 1] * edge) as f32
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use mcore_domain::{ControlCurve, Rational};
    #[test]
    fn bounded_graph_and_repeatability() {
        let c = ControlCurve::constant(Rational::from_integer(440));
        let spec = GraphSpec::new(&[
            DspNode::Noise,
            DspNode::Resonator {
                input: 0,
                frequency: c,
                decay_ms: 300,
            },
            DspNode::Pitch,
            DspNode::Mix { a: 1, b: 2 },
            DspNode::Lowpass {
                input: 3,
                cutoff: c,
            },
        ])
        .unwrap();
        let mut a = GraphVoice::new(spec, 48000.0, 220.0, 0.0, 48000.0, 42);
        let mut b = a;
        let mut peak = 0.0_f32;
        for _ in 0..48000 {
            let x = a.next();
            assert!(x.is_finite());
            assert_eq!(x, b.next());
            peak = peak.max(x.abs());
        }
        assert!(peak > 0.01 && peak <= 1.00001);
    }
}
