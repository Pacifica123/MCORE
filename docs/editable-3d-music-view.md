# Editable 3D music view — U13

U13 closes the MVP roadmap with a third graphical projection of the same
`mcore-application` document. The 3D view is not a second score format.

## Project mapping

Optional `view3d.mcore` stores only presentation choices:

```text
x = time
y = degree
z = pan
size = velocity
color = duration
```

Supported musical parameters are `time`, `degree`, `duration`, `velocity` and
`pan`. Missing file means the defaults above. The editor writes the mapping
atomically and reloads it on the next launch.

## Single-document rule

The browser receives ordinary `ApplicationSnapshot` notes. A point keeps the
same event ID as Pattern Editor. Procedural points are read-only until the
track is materialized. Materialized points can change position, degree,
duration, velocity and pan through revision-guarded `ApplicationCommand`s.
Undo/redo/save therefore operate on the original `.mcore` source.

The canvas performs only projection, camera rotation, hit-testing and direct
X/Y dragging. Direct dragging converts the selected visual axes back into the
mapped musical parameters and submits structured commands. It never writes a
parallel composition file.

## Boundary

U13 is a dependency-free perspective canvas, not a general 3D engine. It does
not add GPU shaders, audio-reactive rendering, video export, HRTF, new DSP or a
new transport. Those are separate post-MVP concerns.

## Exit criterion

- `view3d.mcore` round-trips project-local axis/size/color mappings;
- one event ID can be selected in Pattern and 3D views;
- procedural points remain read-only;
- materialized point edits modify the score accepted by `mcore check`;
- mappings survive editor restart;
- the browser contains no independent score model.
