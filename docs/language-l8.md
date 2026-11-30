# L8 — explicit modules and standard library

In a project score header (before declarations), one directive per line:

```
use std.instruments
include "modules/motif.mcore"
use std.rhythm
```

`include` is relative to the project root, even inside imported files. Normal
path components only, ASCII .mcore paths, no symlinks or traversal. A module
is resolved once, dependencies first; cycles rejected; depth 16, max 64
sources including entry, 8 MiB combined. Imports share a global namespace;
choose unique declaration names. No runtime evaluation or network access.
Compiler diagnostics map to the original file offsets. The file watcher
already observes `.mcore` modules. The raw language parser remains file-free.

Embedded modules: `std.instruments` (std-glass, std-pulsar), `std.rhythm`
(std-cell(root,d), std-offbeat(root,d)), `std.spectral` (std-sweep,
std-sweep-pulse, std-difference). Definitions are ordinary DSL in
`crates/mcore-project/src/std/`; copy into a local module to modify. They
are starting points, not calibrated instrument simulations.

CLI check, probe, render, play and watch load modules. The existing single-file
editor explicitly rejects modular projects rather than flattening imports on
save. Namespaced exports, selective imports, packages and module-aware GUI
editing are future work. See `examples/language-modules`.
