# Iron Horizon — controlled comparison

The legacy example copies the previous 32-bar epic score, including its delay-based room. The expressive example keeps all note degrees, durations, rests, velocities, pan, tempo, and automation; it changes the instrument recipes, room effect and selected articulation. The new version is an unverified initial mix, not a claim of orchestral realism. Some phrases have gaps and therefore intentionally do not trigger legato. Render both with identical settings:

```bash
cargo run --release -p mcore-cli -- render examples/iron-horizon-legacy --sample-rate 48000 --block-size 256 --voices 64 --tail-frames 144000 --format pcm16 --output /tmp/iron-legacy.wav --force
cargo run --release -p mcore-cli -- render examples/iron-horizon-expressive --sample-rate 48000 --block-size 256 --voices 64 --tail-frames 144000 --format pcm16 --output /tmp/iron-expressive.wav --force
```

Compare exposed solo, crescendo and tutti. Do not normalize each stem separately; match playback loudness for timbre evaluation. Native render and subjective listening are required on the target machine.
