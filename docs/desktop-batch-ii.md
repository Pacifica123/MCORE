# Desktop Batch II (D3–D5) — candidate

Base: e811fa0 (Desktop I r2). No new third-party dependencies or intentional MSRV change. The previous browser editor and CLI remain supported. The v2 dock layout resets the v1 layout once; recent projects are retained.

## Launch

```sh
cargo run --locked -p mcore-desktop -- examples/language-modules
# Optional JACK backend (requires system dependencies):
cargo run --locked -p mcore-desktop --features jack-backend -- examples/language-modules
```

PipeWire requires `pw-cat` or `pw-play` and a running audio session. Auto selects the existing backend policy. The transport settings choose backend, sample rate, block size, voice limit and arrangement route. Output channel geometry follows spatial decoding; stereo JACK constraints are inherited. Errors are reported rather than simulated. No physical audio input or MIDI hardware control is introduced.

## D3: transport / offline export

Current valid revision + captured sidecar buffers -> worker preparation of assets, plugin graph, spatial scene and scheduler snapshot -> control worker opens output and constructs DSP -> renderer. Draft errors do not replace playing audio. The prepared key includes session generation, revision, settings and transient audition flags; stale worker results are discarded. `Apply latest (reset)` is explicit. It replaces the output stream at the rendered cursor after preparation; device/engine startup failure may stop the old stream. `Reprepare` reloads disk assets. Assets and plugin binaries are not immutable copies of the filesystem prior to worker preparation.

Pause emits zeros and keeps DSP/capture state and rendered cursor. Resume continues state. Device-buffered sound can precede the pause. Stop releases the output; PipeWire has a non-realtime child watchdog to unblock writes when stopped. Cursor is rendered frames, not a hardware DAC timestamp. Seek and loop perform **reset**, not historical DSP preroll; active notes are prepared off-thread, bounded by voice count, and recreated at the cursor. Loop has an exact half-open sample range; out-of-range/over-capacity starts are errors. Reset history includes mixer delay, reverb and plugin state; capture retains its own loop across a transport loop. Seek reopens the output and disarms current capture. Offline-only physical instruments remain offline-only. No realtime device qualification is claimed.

Meters are actual output and per-bus post-fader peak (last rendered block); plugin counters aggregate actual chain processing. No fabricated CPU/latency reading. Timeline route/geometry is that of the prepared snapshot; audio may be an older revision. WAV export renders the canonical score, not transient mute/solo/bypass; route, rate, block, voice count, PCM16/float32, tail and overwrite are explicit. Worker cancellation is checked at render block boundaries and before publishing the temporary file. Cancellation during asset preparation is not immediate. File I/O and GUI remain outside the audio callback.

## D4: graphical score

Piano Roll uses the selected track clock and tuning. Degree axis uses actual tuning step count; it does not assume 12-TET. The horizontal axis is local rational beats. Drag operations quantize once to the selected denominator; unsnapped pointer gestures use 1/4096 beats, not infinite precision. Exact text controls accept integer or fraction. A gesture sends one session transaction (internally validated sequentially); stale drafts are read-only. Double-click blank adds a stable explicit event, Ctrl-click selects up to 256, right edge resizes, controls set position, degree, duration, velocity/pan, duplicate, delete, transpose and copy/paste. Copy/paste requires the same tuning. Generated notes are read-only; `Materialize copy` is explicit and retains provenance. Source navigation is available; parameter editing of procedural patterns remains in Code. Unsupported pitch/time projections are counted, not converted or deleted. New tracks and authored notes are normal DSL; no GUI score file.

Timeline shows scheduled intervals in seconds, route section visits, actual Hz on hover, track selection and double-click seek. Notes are cached by prepared snapshot; visible interval index and 8000-drawn-note cap bound painting per track. Huge overlapping regions and many tracks can still be expensive. No clip arrangement graph editing, velocity lane, free Hz/ratio editing grid, or complete graphical pattern editor yet. Some controls are buttons rather than dedicated DAW keyboard shortcuts; graphical acceptance requires manual tests.

## D5: mixing

Gain/pan, routing and send destinations/levels, bus/send creation, existing automation point changes are validated source edits via one session history. Fader resolution 1/1000; exact values remain in DSL. Routing graph distinguishes main, direct and delayed sends. Compiler/domain checks remain authoritative, including cycle and feedback constraints. Automation graph shows base vs automation presence, not evaluated instantaneous fader value. Creating/removing automation lanes/points, buses/sends and plugin graph authoring remain available via DSL. Mute/solo/bypass are session-only audition flags; Apply required. Solo retains the upstream input subtree and downstream graph, including sends; mute zeros bus gain and suppresses its gain automation in the transient document. Sidecar plugin names and presence are not proof of successful initialization; aggregate host counters reflect actual processing. Existing CLAP isolation/fail-open behavior is preserved.

Internal capture uses preallocated existing bus capture processor, selected source/return and clock length; optional WAV writes to a project-relative path after stopping, never overwrites. No automatic new sampler declaration. Arm and apply/play; completed buffer repeats into return. Loop transport if the score would end before further audition. No physical inputs.

## Qualification

Automated gates: rustfmt, locked workspace check/test, native binary build, headless Desktop and legacy workflow, offline WAV and arrangement/capture regression, repository contracts. New tests cover controlled exact range and loop boundaries, pause/resume, export cancellation without publication or overwrite, rational event/source roundtrip, common undo/redo, routing group rejection, and worker preparation of modular score. No native toolchain available in the patch preparation environment; compile/test/build are NOT RUN here. Repository contracts and archive validation are static PASS, not a substitute for Rust tests.

Manual checks on the target Linux desktop:

1. Open `examples/language-modules` (copy to a disposable project). Play, pause, resume, seek, loop, stop. Invalid code should not interrupt audio. Correct it and Apply. Confirm actual output, reported backend, rate, peaks and rendered cursor. Repeat with missing audio device. Check shutdown while playing and paused.
2. In Piano Roll choose `lead` (19 EDO), add a note at 1/7 beat, select and drag/resize; generated notes remain read-only. Materialize a copy, change a note, undo and redo. Save and reopen via CLI; module contents remain intact.
3. Add a group bus, reroute a track, change gain/pan, create a send. Attempt a cycle and confirm rejection. Try transient mute/solo, then Apply; WAV should ignore audition flags. Exercise existing automation in `examples/nonlinear-pulse` or mixer fixtures. Inspect plugin counters with an actual plugin fixture.
4. Export a WAV, compare against CLI with identical parameters; cancel another export. Arm internal capture on a suitable separate source/return fixture and stop after completing the buffer. Check output path and file.
5. Open a large procedural score, navigate Timeline and Piano Roll, assess interaction responsiveness and UI sizing. Dock panels as needed.

This is a D3–D5 implementation candidate, not a declaration that all D4/D5 exit criteria or native audio qualification are satisfied. No D6–D8 implementation is implied.
