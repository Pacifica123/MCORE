//! Bounded, topologically ordered mono DSP graph. No feedback or implicit casts.
use crate::{ControlCurve, PulseSpec, Rational};
pub const MAX_DSP_NODES: usize = 8;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DspNode {
    Pitch,
    Sine(ControlCurve),
    Pulse(PulseSpec),
    Noise,
    Gain {
        input: u8,
        amount: ControlCurve,
    },
    Mix {
        a: u8,
        b: u8,
    },
    Multiply {
        a: u8,
        b: u8,
    },
    Lowpass {
        input: u8,
        cutoff: ControlCurve,
    },
    Highpass {
        input: u8,
        cutoff: ControlCurve,
    },
    Resonator {
        input: u8,
        frequency: ControlCurve,
        decay_ms: u32,
    },
    Saturate {
        input: u8,
        drive: ControlCurve,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GraphSpec {
    nodes: [DspNode; MAX_DSP_NODES],
    len: u8,
}
impl GraphSpec {
    pub fn new(nodes: &[DspNode]) -> Option<Self> {
        if nodes.is_empty() || nodes.len() > MAX_DSP_NODES {
            return None;
        }
        let range = |c: ControlCurve, min: i64, max: i64| {
            c.within(Rational::from_integer(min), Rational::from_integer(max))
        };
        for (index, node) in nodes.iter().enumerate() {
            let earlier = |i: u8| usize::from(i) < index;
            let valid = match *node {
                DspNode::Pitch | DspNode::Noise | DspNode::Pulse(_) => true,
                DspNode::Sine(rate) => {
                    rate.within(Rational::new(1, 100).ok()?, Rational::from_integer(20000))
                }
                DspNode::Gain { input, amount } => earlier(input) && range(amount, 0, 1),
                DspNode::Mix { a, b } | DspNode::Multiply { a, b } => earlier(a) && earlier(b),
                DspNode::Lowpass { input, cutoff } | DspNode::Highpass { input, cutoff } => {
                    earlier(input) && range(cutoff, 1, 20000)
                }
                DspNode::Resonator {
                    input,
                    frequency,
                    decay_ms,
                } => earlier(input) && range(frequency, 1, 20000) && (1..=5000).contains(&decay_ms),
                DspNode::Saturate { input, drive } => earlier(input) && range(drive, 0, 8),
            };
            if !valid {
                return None;
            }
        }
        let mut graph = Self {
            nodes: [DspNode::Pitch; MAX_DSP_NODES],
            len: nodes.len() as u8,
        };
        graph.nodes[..nodes.len()].copy_from_slice(nodes);
        Some(graph)
    }
    pub fn nodes(&self) -> &[DspNode] {
        &self.nodes[..usize::from(self.len)]
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_forward_edges() {
        assert!(GraphSpec::new(&[DspNode::Mix { a: 0, b: 0 }]).is_none());
        assert!(GraphSpec::new(&[DspNode::Pitch, DspNode::Mix { a: 0, b: 1 }]).is_none());
        assert!(GraphSpec::new(&[DspNode::Pitch, DspNode::Mix { a: 0, b: 0 }]).is_some());
    }
}
