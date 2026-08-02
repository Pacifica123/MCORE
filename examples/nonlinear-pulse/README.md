# Nonlinear Pulse

This project is the executable U11 reference graph. It has two deterministic
trajectories selected before scheduling:

```bash
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route full
cargo run -p mcore-cli -- probe examples/nonlinear-pulse --route sparse
```

`full` visits `intro → drive → drive → ending`; `sparse` visits
`intro → sparse → ending`. The repeated `drive` visit is bounded in the source
graph and expanded before the real-time callback starts.
