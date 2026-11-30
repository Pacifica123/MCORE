use mcore_application::{ApplicationCommand, EditingSession, SourceBuffers};
use mcore_domain::Rational;
use mcore_project::load_project;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "mcore-d1-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("score")).unwrap();
        fs::create_dir(root.join("modules")).unwrap();
        let base =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/language-modules");
        fs::copy(base.join("mcore.toml"), root.join("mcore.toml")).unwrap();
        fs::copy(base.join("assertions.mcore"), root.join("assertions.mcore")).unwrap();
        let entry = fs::read_to_string(base.join("score/main.mcore")).unwrap();
        let module = fs::read_to_string(base.join("modules/motif.mcore")).unwrap();
        fs::write(
            root.join("score/main.mcore"),
            entry.replace("bus master = master(gain: 1/2)\n", ""),
        )
        .unwrap();
        fs::write(
            root.join("modules/motif.mcore"),
            format!("{module}\n// комментарий сохраняется\nbus master = master(gain: 1/2)\n"),
        )
        .unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
    fn module(&self) -> PathBuf {
        self.0.join("modules/motif.mcore")
    }
    fn entry(&self) -> PathBuf {
        self.0.join("score/main.mcore")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn gain(n: i64, d: u64) -> ApplicationCommand {
    ApplicationCommand::SetBusGain {
        bus_id: "bus:master".into(),
        gain: Rational::new(n, d).unwrap(),
    }
}
fn validate(session: &mut EditingSession) {
    let result = session.validation_input().run();
    assert!(session.accept_validation(result));
}

#[test]
fn module_structural_round_trip_and_group_atomicity() {
    let fixture = Fixture::new();
    let mut session = EditingSession::open(&fixture.0).unwrap();
    assert!(
        session.diagnostics().is_empty(),
        "{:?}",
        session.diagnostics()
    );
    let module = fixture.module();
    let entry = fixture.entry();
    let original = session.buffers()[&module].clone();
    let entry_original = session.buffers()[&entry].clone();
    let initial = session.valid().unwrap().1.document().clone();
    assert!(
        session
            .structural_many(0, vec![gain(3, 4), gain(2, 1)])
            .is_err()
    );
    assert_eq!(session.revision(), 0);
    assert_eq!(session.buffers()[&module], original);
    session.structural(0, gain(3, 4)).unwrap();
    // Structural edits use the existing rational_source formatter (spaces around `/`).
    // Compare the entire module so bytes outside the replaced value remain protected.
    let edited = original.replace("gain: 1/2", "gain: 3 / 4");
    assert_eq!(session.buffers()[&module], edited);
    assert_eq!(
        session.valid().unwrap().1.document().buses[0].gain().get(),
        Rational::new(3, 4).unwrap()
    );
    assert_eq!(session.buffers()[&entry], entry_original);
    assert_eq!(session.valid().unwrap().1.document().tracks, initial.tracks);
    assert_eq!(fs::read_to_string(&module).unwrap(), original);
    session.undo().unwrap();
    validate(&mut session);
    assert_eq!(session.buffers()[&module], original);
    session.redo().unwrap();
    validate(&mut session);
    assert_eq!(session.buffers()[&module], edited);
    let expected = session.valid().unwrap().1.document().clone();
    session.save(None).unwrap();
    assert!(!session.is_dirty());
    let reopened = load_project(&fixture.0).unwrap();
    assert_eq!(reopened.document(), &expected);
    assert_eq!(fs::read_to_string(entry).unwrap(), entry_original);
    assert_eq!(fs::read_to_string(module).unwrap(), edited);
    assert_eq!(
        reopened.document().buses[0].gain().get(),
        Rational::new(3, 4).unwrap()
    );
}

#[test]
fn invalid_overlay_stale_result_and_recovery_keep_last_valid() {
    let fixture = Fixture::new();
    let module = fixture.module();
    let mut session = EditingSession::open(&fixture.0).unwrap();
    let old = session.validation_input();
    let base = session.buffers()[&module].clone();
    let broken = format!("{base}\n@\n");
    session
        .replace(0, SourceBuffers::from([(module.clone(), broken.clone())]))
        .unwrap();
    assert!(session.replace(0, SourceBuffers::new()).is_err());
    assert!(!session.accept_validation(old.run()));
    validate(&mut session);
    assert_eq!(session.valid().unwrap().0, 0);
    assert!(
        session
            .diagnostics()
            .iter()
            .any(|d| d.range.path == module.display().to_string()
                && d.range.start.byte >= base.len())
    );
    assert!(session.structural(session.revision(), gain(1, 3)).is_err());
    assert_eq!(fs::read_to_string(&module).unwrap(), base);
    assert!(
        session
            .resolved_sources()
            .iter()
            .any(|s| s.path == module.display().to_string())
    );
    drop(session);
    let mut recovered = EditingSession::open(&fixture.0).unwrap();
    assert_eq!(recovered.buffers()[&module], broken);
    assert!(recovered.is_dirty());
    assert_eq!(recovered.valid().unwrap().0, 0);
    recovered.undo().unwrap();
    validate(&mut recovered);
    assert!(!recovered.is_dirty());
    assert!(recovered.diagnostics().is_empty());
    recovered.redo().unwrap();
    validate(&mut recovered);
    recovered.save(Some(&module)).unwrap();
    assert!(!recovered.is_dirty());
    assert!(load_project(&fixture.0).is_err());
    assert_eq!(fs::read_to_string(&module).unwrap(), broken);
}

#[test]
fn conflict_blocks_save_and_explicit_reload_preserves_backup() {
    let fixture = Fixture::new();
    let module = fixture.module();
    let mut session = EditingSession::open(&fixture.0).unwrap();
    let base = session.buffers()[&module].clone();
    session
        .replace(
            0,
            SourceBuffers::from([(module.clone(), format!("{base}// local\n"))]),
        )
        .unwrap();
    let external = format!("{base}// external\n");
    fs::write(&module, &external).unwrap();
    assert_eq!(session.conflicts(), vec![module.clone()]);
    assert!(session.save(None).is_err());
    assert!(EditingSession::open(&fixture.0).is_err());
    let backup = session.archive_recovery().unwrap().unwrap();
    assert!(backup.is_file());
    let reopened = EditingSession::open(&fixture.0).unwrap();
    assert_eq!(reopened.buffers()[&module], external);
}

#[test]
fn multi_file_text_transaction_and_typing_group() {
    let fixture = Fixture::new();
    let module = fixture.module();
    let entry = fixture.entry();
    let mut session = EditingSession::open(&fixture.0).unwrap();
    let initial = session.buffers().clone();
    session
        .replace(
            0,
            SourceBuffers::from([
                (module.clone(), format!("{}// m\n", initial[&module])),
                (entry.clone(), format!("{}// e\n", initial[&entry])),
            ]),
        )
        .unwrap();
    assert!(session.dirty(&module) && session.dirty(&entry));
    session.undo().unwrap();
    assert_eq!(session.buffers(), &initial);
    let revision = session.revision();
    session
        .type_text(
            revision,
            module.clone(),
            format!("{}// a", initial[&module]),
            99,
        )
        .unwrap();
    session
        .type_text(
            session.revision(),
            module.clone(),
            format!("{}// ab", initial[&module]),
            99,
        )
        .unwrap();
    session.undo().unwrap();
    assert_eq!(session.buffers(), &initial);
}

#[test]
fn import_cycles_and_traversal_rejected_in_overlay_without_disk_writes() {
    let fixture = Fixture::new();
    let module = fixture.module();
    let mut session = EditingSession::open(&fixture.0).unwrap();
    let base = session.buffers()[&module].clone();
    session
        .replace(
            0,
            SourceBuffers::from([(
                module.clone(),
                format!("include \"score/main.mcore\"\n{base}"),
            )]),
        )
        .unwrap();
    validate(&mut session);
    assert!(
        session
            .diagnostics()
            .iter()
            .any(|d| d.message.contains("cyclic"))
    );
    session
        .replace(
            session.revision(),
            SourceBuffers::from([(
                module.clone(),
                format!("include \"../outside.mcore\"\n{base}"),
            )]),
        )
        .unwrap();
    validate(&mut session);
    assert!(
        session
            .diagnostics()
            .iter()
            .any(|d| d.message.contains("normal project-relative"))
    );
    assert_eq!(fs::read_to_string(module).unwrap(), base);
}

#[test]
fn sidecar_diagnostics_and_open_generation() {
    let fixture = Fixture::new();
    let assertions = fixture.0.join("assertions.mcore");
    let mut session = EditingSession::open(&fixture.0).unwrap();
    let stale = session.validation_input();
    let mut second = EditingSession::open(&fixture.0).unwrap();
    assert!(!second.accept_validation(stale.run()));
    session
        .replace(
            0,
            SourceBuffers::from([(
                assertions.clone(),
                "# comment\nassert peak <= nope\n".into(),
            )]),
        )
        .unwrap();
    validate(&mut session);
    assert_eq!(session.valid().unwrap().0, 0);
    assert!(
        session
            .diagnostics()
            .iter()
            .any(|d| d.range.path == assertions.display().to_string() && d.range.start.line == 2)
    );
}

#[test]
fn workstation_note_and_routing_transactions_preserve_modules() {
    use mcore_application::ApplicationCommand as C;
    let f = Fixture::new();
    let mut s = EditingSession::open(&f.0).unwrap();
    let original = s.buffers()[&f.entry()].clone();
    let module = s.buffers()[&f.module()].clone();
    let q = |n, d| Rational::new(n, d).unwrap();
    s.structural(
        0,
        C::AddEvent {
            track_id: "track:lead".into(),
            position: q(1, 7),
            duration: q(2, 7),
            degree: 18,
            velocity: q(3, 5),
            pan: q(-1, 3),
            source_event: None,
            performance: mcore_domain::PerformanceGesture::DEFAULT,
        },
    )
    .unwrap();
    let added = s.buffers()[&f.entry()].clone();
    assert!(added.contains("for i in 0..8"));
    assert_eq!(s.buffers()[&f.module()], module);
    let event = "event:lead.gui-00000";
    let n = s
        .valid()
        .unwrap()
        .1
        .document()
        .tracks
        .iter()
        .flat_map(|t| t.notes())
        .find(|n| n.id().as_str() == event)
        .unwrap();
    assert_eq!(n.start().value(), q(1, 7));
    assert_eq!(n.duration().value(), q(2, 7));
    assert_eq!(n.pan().get(), q(-1, 3));
    s.structural_many(
        s.revision(),
        vec![
            C::SetEventPosition {
                event_id: event.into(),
                position: q(3, 7),
            },
            C::SetEventDegree {
                event_id: event.into(),
                degree: 20,
            },
        ],
    )
    .unwrap();
    s.undo().unwrap();
    validate(&mut s);
    assert_eq!(s.buffers()[&f.entry()], added);
    s.undo().unwrap();
    validate(&mut s);
    assert_eq!(s.buffers()[&f.entry()], original);
    s.redo().unwrap();
    validate(&mut s);
    s.append_declaration(
        s.revision(),
        "bus alt = group(output: master, gain: 1/2, pan: 0)",
    )
    .unwrap();
    s.structural_many(
        s.revision(),
        vec![
            C::SetTrackOutput {
                track_id: "track:lead".into(),
                output: "bus:alt".into(),
            },
            C::SetBusPan {
                bus_id: "bus:alt".into(),
                pan: q(-1, 3),
            },
        ],
    )
    .unwrap();
    let before = s.buffers().clone();
    let rev = s.revision();
    assert!(
        s.structural_many(
            rev,
            vec![
                C::SetBusPan {
                    bus_id: "bus:alt".into(),
                    pan: q(1, 3)
                },
                C::SetBusOutput {
                    bus_id: "bus:alt".into(),
                    output: "bus:alt".into()
                }
            ]
        )
        .is_err()
    );
    assert_eq!(s.buffers(), &before);
    assert_eq!(s.revision(), rev);
    let expected = s.valid().unwrap().1.document().clone();
    s.save(None).unwrap();
    assert_eq!(load_project(&f.0).unwrap().document(), &expected);
    assert_eq!(fs::read_to_string(f.module()).unwrap(), module);
}
