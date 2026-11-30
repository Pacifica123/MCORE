# Desktop Batch I: D0–D2

Base: `fe2feb9`. One integrated patch; native shell and editor depend on the same session and language services. No change to project format, audio engine, language semantics, workspace version or Rust 1.85 contract. Legacy HTTP editor remains available through its existing CLI, not used by Desktop.

## Build / launch

```sh
cargo build --locked -p mcore-desktop
cargo run --locked -p mcore-desktop -- examples/language-modules
cargo run --locked -p mcore-desktop -- --check-session examples/language-modules
```

Native eframe 0.31.1 / egui_dock 0.16.0 (egui 0.31), Glow, X11 and Wayland. rfd 0.15.3 uses the XDG desktop portal; a functioning portal is needed for the picker. On Arch/Manjaro: Rust 1.85 or newer, pkgconf, Mesa/OpenGL or vendor driver, libxkbcommon, wayland, libx11/libxcb, libxi, an appropriate xdg-desktop-portal backend. On Debian/Ubuntu see CI's package step. No mandatory audio device. No display produces an explicit failure; CLI and `--check-session` work headlessly. The CLI graph must exclude GUI crates.

Direct dependencies are pinned; Cargo's incompatible-rust-versions fallback is enabled. The delivery environment lacks Cargo/rustfmt and registry DNS. The original lockfile is deliberately not fabricated: devctl's first build resolves and updates it, then locked tests/build must pass and devctl commits the result. Formatting is normalized by the first gate. Transitive MSRV and native API compatibility are not qualified by this delivery alone.

## Editing model

`EditingSession` owns source buffers, saved texts, revision, last valid document and shared undo/redo. `load_project_overlay` uses the same L8 resolver as disk loading; existing paths only, built-in libraries read-only. Source segments retain original file and byte offsets. Structural commands are planned using the existing CST edits, mapped back to a single real source, and committed as one validated transaction. Failed groups do not commit; generated events retain explicit materialization rules. The validated document exposes exact clock/tuning/pitch/time data, rather than a second GUI music model.

A validation input is bound to the session generation and revision. Worker results for different generations/revisions are discarded. Invalid drafts retain last valid; audio revision is unavailable until D3. Save is independent of validation. Existing source files and supported sidecars can be edited; the manifest is read-only. External edits are polled and checked again before writing. Dirty text is journaled in `.mcore-desktop-recovery`; conflicting recovery requires explicit resolution. Save all preflights conflicts and writes files individually using synced temporary files and rename. It is not an atomic multi-file filesystem commit; the journal allows recovery of remaining dirty changes after an interrupted save. No guarantee against a concurrent external writer in the narrow check/rename race. Journal and GUI layout are not canonical score state. Undo uses bounded snapshots (64 entries, 32 MiB per stack); adjacent typing can coalesce. Inventory limits: 256 local source files / 32 MiB total / 8 MiB per file in addition to L8 resolver limits. No new files/modules via UI in this batch.

## IDE

Project and code tabs, dark resizable dock layout, recent projects, native file picker, Problems navigation, outline, syntax colors, lexical and scoped symbol index, catalog-based completion/help, active argument, definition navigation, search/replace, line numbers, go-to-line, bracket insertion, indentation, block movement, ordinary clipboard operations and unified session history. Score panel exposes actual last-valid tracks/buses and structural commands. Validation is debounced and runs on a worker after edits; initial loading, saving and structural actions are synchronous. Byte/character conversions distinguish UTF-8 offsets from editor cursor indices.

Known partial D2 criteria: semantic indexing and completion are lexer/scope-derived, not a complete parser-derived typed symbol table; not all catalog signatures have complete metadata, nor is graph completion fully type-directed. Folded blocks use a read-only preview, not an editable folded buffer. Sidecar validation does not prepare assets, plugin processes or audio snapshots. TextEdit is not virtualized; editing above 512 KiB per file is deliberately restricted. Layout, IME, clipboard, DPI and portal behavior need native manual verification. No transport, playback, timeline, piano roll, or release packaging (D3–D8); L12 is not reintroduced.

## Qualification

Automated gates: rustfmt, workspace all-targets check and tests, locked desktop build, headless CLI dependency and modular-project checks, repository and existing legacy application/language checks. New Rust tests cover modular roundtrip and source-preserving structural transactions, invalid draft, recovery, external conflicts, revision staleness, history, path/cycle integrity and sidecars; language tests cover UTF-8, scopes and argument hints. Local delivery checks only cover archive/devctl format, payload replay, manifest parsing and Python repository contracts. Rust tests and GUI launch remain NOT RUN in the delivery environment.

Manual gate on Linux: launch under Wayland and X11; open empty shell and modular example; cancel file picker; drag/dock/close/reopen panels and restart to check layout; zoom and DPI; type Cyrillic using IME, copy/cut/paste; insert and fix a bad token in a module, follow Problems to the original source, verify previous valid revision remains; use completion and definition across modules; save and reopen with CLI; exercise undo/redo and external conflict; restart with dirty journal. Test large procedural project responsiveness and graphics driver failures. Do not mark D0–D2 complete until the automated gates and relevant manual scenarios pass and partial D2 criteria are resolved.

### Qualification retry r2

The first user-side run compiled the workspace (including `mcore-desktop`), and all five legacy application tests plus five of six desktop session tests passed. The sixth failed at the full-module string assertion: the pre-existing `rational_source` emits `3 / 4`, not `3/4`. This is the intended replacement span, not a change outside the edited value. The retry keeps the byte-exact source assertion with the actual formatter contract, adds explicit exact gain checks before save and after CLI loader reopen, and asserts the entire module after redo and save. It also makes the diagnostic underline width explicitly `f32` to remove a future-compatibility warning. No gate removed or relaxed; remaining Rust tests and native manual checks are not yet qualified. Base remains `fe2feb9` after automatic rollback.
