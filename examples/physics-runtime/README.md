# PH5 integration witness

Three force gates in 19-EDO, two on a shared persistent resonator and one on
an independent high resonator. Dry stereo; no samples. Synthetic parameters
and uncalibrated body-velocity observation. Not yet a guitar or violin.

```
cargo run --release -p mcore-cli -- render examples/physics-runtime --sample-rate 48000 --block-size 256 --voices 1 --format float32 --tail-frames 24000 --output /tmp/ph5.wav --force
```

The gap between the first two gates is intentional: state continues to
advance. Increase tail frames to hear decay after the score ends.
