# L6 — bounded DSP graphs

`instrument g = builtin.graph(NODE, ...)`: 1–8 mono nodes, zero-based references to earlier nodes, last node is output. No recursion, user feedback, plugins, or dynamic allocation in the sample loop. The immutable graph is Arc-shared by scheduled events; the voice copies its small fixed graph/state on activation (no Arc operations in sample loop). `InstrumentKind` is Clone, no longer Copy; `ScheduledNote::instrument_kind_ref()` is available for borrowing. Old DSL and synthesis paths unchanged.

| Node | Contract |
|---|---|
| `pitch()` | sine at tuned note pitch |
| `sine(rate)` | 0.01..20000 Hz, scalar/curve |
| `pulse(rate,duty,amplitude,harmonics)` | L5 periodic voice |
| `heterodyne(a,b,duty,amplitude,harmonics)` | L5 difference projection |
| `noise()` | deterministic white noise, note id/start + sample index + node |
| `gain(input,amount)` | 0..1, scalar/curve |
| `mix(a,b)` | mean of inputs |
| `multiply(a,b)` | product |
| `lowpass(input,cutoff)` / `highpass(input,cutoff)` | bounded one-pole, 1..20000 Hz, scalar/curve; highpass scales residual by 1/2 |
| `resonator(input,frequency,decay)` | normalized complex-pole resonator, 1..20000 Hz, decay 1..5000 ms (T60), scalar/curve frequency |
| `saturate(input,drive)` | tanh, 0..8, scalar/curve |

Example (nodes indexed 0..5):

```mcore
curve sweep = linear(0, 7 Hz, 1/2, 220 Hz, 1, 1760 Hz)
curve level = linear(0, 1/5, 1/2, 1, 1, 0)
instrument g = builtin.graph(
    pulse(curve(sweep), 1/10, 1, 16),
    pitch(),
    multiply(0, 1),
    resonator(2, 1320 Hz, 300 ms),
    mix(2, 3),
    gain(4, curve(level)),
)
```

Graph execution uses the normal voice pool, note pan and bus mixer. Parameters are evaluated at normalized gate time. There is no graph tail after gate off; edge fades are 2 ms. Stateful filters/resonators reset on seek/snapshot replacement (oscillator phases and deterministic noise are seek-addressable); they are not full physical body models. No global alias-free claim: modulation/product/saturation may create out-of-band energy; oversampling and arbitrary-rate DSP domains remain future work. Cutoffs/oscillator components are bounded relative to sample rate. No inter-note phase continuity. CPU cost bounded by 8 nodes and at most 32 partials per pulse node, but callback deadlines have not been benchmarked. L6 is deliberately feed-forward; L7/L11 should address spatial graphs and further runtime optimizations, respectively.

`examples/language-dsp` is a no-assets native integration witness. `tools/check_language_dsp.py graph` checks both discovery and headless block-size determinism.
