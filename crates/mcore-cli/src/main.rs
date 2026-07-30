use mcore_audio::{
    BackendKind, OutputRequest, PlaybackMode, RealtimeRenderer, StopToken, open_output,
};
use mcore_domain::{EXPERIMENTAL_FORMAT_VERSION, ProjectDocument, Rational};
use mcore_engine::{HeadlessBackend, SineEngine};
use mcore_project::{Diagnostic, ProjectWatchEvent, ProjectWatcher, load_project};
use mcore_scheduler::{ExecutionSnapshot, SampleRate, prepare_snapshot};
use std::env;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const DEFAULT_POLL_MILLISECONDS: u64 = 250;
const DEFAULT_SAMPLE_RATE: u32 = 48_000;
const DEFAULT_BLOCK_FRAMES: usize = 256;
const DEFAULT_MAXIMUM_VOICES: usize = 64;

const HELP: &str = "\
MCORE — Music Computational Orchestration and Rhythmic Engine

Usage:
  mcore check [PROJECT]                 Parse and validate a project folder
  mcore play [PROJECT] [OPTIONS]        Play through PipeWire or JACK
  mcore probe [PROJECT] [OPTIONS]       Schedule and run the headless synth
  mcore watch [PROJECT] [--poll-ms N]   Watch external-editor changes
  mcore contracts                       Show fixed product contracts
  mcore --version                       Show the program version
  mcore --help                          Show this help

Probe options:
  --sample-rate N    Frames per second (default: 48000)
  --block-size N     Headless processing block (default: 256)
  --voices N         Preallocated sine voices (default: 64)

Play options:
  --backend NAME     auto, pipewire, or jack (default: auto)
  --sample-rate N    Requested rate; PipeWire default is 48000
  --block-size N     Requested block; PipeWire default is 256
  --voices N         Preallocated sine voices (default: 64)
  --loop             Repeat until Enter is pressed

PROJECT defaults to the current directory. JACK owns its server geometry, so
explicit rate/block requests must match it. Probe never opens an audio device.
";

#[derive(Clone, Debug, Eq, PartialEq)]
enum Command {
    Check(PathBuf),
    Contracts,
    Help,
    Play {
        project: PathBuf,
        backend: BackendKind,
        sample_rate: Option<u32>,
        block_frames: Option<usize>,
        maximum_voices: usize,
        looping: bool,
    },
    Probe {
        project: PathBuf,
        sample_rate: u32,
        block_frames: usize,
        maximum_voices: usize,
    },
    Version,
    Watch {
        project: PathBuf,
        poll_ms: u64,
    },
}

fn parse_command(arguments: &[String]) -> Result<Command, String> {
    let Some(command) = arguments.first().map(String::as_str) else {
        return Ok(Command::Help);
    };
    match command {
        "--help" | "-h" | "help" if arguments.len() == 1 => Ok(Command::Help),
        "--version" | "-V" | "version" if arguments.len() == 1 => Ok(Command::Version),
        "contracts" if arguments.len() == 1 => Ok(Command::Contracts),
        "check" => match arguments.get(1..) {
            Some([]) => Ok(Command::Check(PathBuf::from("."))),
            Some([project]) => Ok(Command::Check(PathBuf::from(project))),
            _ => Err("check accepts at most one PROJECT argument".to_owned()),
        },
        "play" => parse_play(&arguments[1..]),
        "probe" => parse_probe(&arguments[1..]),
        "watch" => parse_watch(&arguments[1..]),
        other => Err(format!("unknown command {other:?}")),
    }
}

fn parse_play(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut backend = BackendKind::Auto;
    let mut sample_rate = None;
    let mut block_frames = None;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut looping = false;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--backend" => {
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--backend requires a name".to_owned())?;
                backend = raw.parse()?;
                index += 2;
            }
            "--sample-rate" => {
                sample_rate = Some(parse_positive_option(arguments, index, "--sample-rate")?);
                index += 2;
            }
            "--block-size" => {
                block_frames = Some(parse_positive_option(arguments, index, "--block-size")?);
                index += 2;
            }
            "--voices" => {
                maximum_voices = parse_positive_option(arguments, index, "--voices")?;
                index += 2;
            }
            "--loop" => {
                if looping {
                    return Err("--loop may only be specified once".to_owned());
                }
                looping = true;
                index += 1;
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown play option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "play accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }

    Ok(Command::Play {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        backend,
        sample_rate,
        block_frames,
        maximum_voices,
        looping,
    })
}

fn parse_probe(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut sample_rate = DEFAULT_SAMPLE_RATE;
    let mut block_frames = DEFAULT_BLOCK_FRAMES;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--sample-rate" => {
                sample_rate = parse_positive_option(arguments, index, "--sample-rate")?;
                index += 2;
            }
            "--block-size" => {
                block_frames = parse_positive_option(arguments, index, "--block-size")?;
                index += 2;
            }
            "--voices" => {
                maximum_voices = parse_positive_option(arguments, index, "--voices")?;
                index += 2;
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown probe option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "probe accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }

    Ok(Command::Probe {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        sample_rate,
        block_frames,
        maximum_voices,
    })
}

fn parse_positive_option<T>(arguments: &[String], index: usize, option: &str) -> Result<T, String>
where
    T: std::str::FromStr + PartialEq + Default,
{
    let raw = arguments
        .get(index + 1)
        .ok_or_else(|| format!("{option} requires a positive integer value"))?;
    let value = raw
        .parse::<T>()
        .map_err(|_| format!("invalid {option} value {raw:?}"))?;
    if value == T::default() {
        return Err(format!("{option} must be positive"));
    }
    Ok(value)
}

fn parse_watch(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut poll_ms = DEFAULT_POLL_MILLISECONDS;
    let mut index = 0;
    while index < arguments.len() {
        if arguments[index] == "--poll-ms" {
            let raw = arguments
                .get(index + 1)
                .ok_or_else(|| "--poll-ms requires an integer value".to_owned())?;
            poll_ms = raw
                .parse()
                .map_err(|_| format!("invalid --poll-ms value {raw:?}"))?;
            if poll_ms == 0 {
                return Err("--poll-ms must be positive".to_owned());
            }
            index += 2;
        } else if arguments[index].starts_with('-') {
            return Err(format!("unknown watch option {:?}", arguments[index]));
        } else if project.is_some() {
            return Err("watch accepts at most one PROJECT argument".to_owned());
        } else {
            project = Some(PathBuf::from(&arguments[index]));
            index += 1;
        }
    }

    Ok(Command::Watch {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        poll_ms,
    })
}

fn main() -> ExitCode {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let command = match parse_command(&arguments) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{error}\n\n{HELP}");
            return ExitCode::from(2);
        }
    };

    match command {
        Command::Help => print!("{HELP}"),
        Command::Version => println!("mcore {}", env!("CARGO_PKG_VERSION")),
        Command::Contracts => print_contracts(),
        Command::Check(project) => return check_project(project),
        Command::Play {
            project,
            backend,
            sample_rate,
            block_frames,
            maximum_voices,
            looping,
        } => {
            return play_project(
                project,
                backend,
                sample_rate,
                block_frames,
                maximum_voices,
                looping,
            );
        }
        Command::Probe {
            project,
            sample_rate,
            block_frames,
            maximum_voices,
        } => {
            return probe_project(project, sample_rate, block_frames, maximum_voices);
        }
        Command::Watch { project, poll_ms } => return watch_project(project, poll_ms),
    }
    ExitCode::SUCCESS
}

fn play_project(
    project: PathBuf,
    backend: BackendKind,
    requested_sample_rate: Option<u32>,
    requested_block_frames: Option<usize>,
    maximum_voices: usize,
    looping: bool,
) -> ExitCode {
    let project = match load_project(&project) {
        Ok(project) => project,
        Err(diagnostics) => {
            print_diagnostics(&diagnostics);
            return ExitCode::FAILURE;
        }
    };
    let request = match OutputRequest::new(backend, requested_sample_rate, requested_block_frames) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("invalid output configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    let output = match open_output(request) {
        Ok(output) => output,
        Err(error) => {
            eprintln!("cannot open audio output: {error}");
            return ExitCode::FAILURE;
        }
    };
    let descriptor = output.descriptor();
    let sample_rate = match SampleRate::new(descriptor.sample_rate) {
        Ok(sample_rate) => sample_rate,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let snapshot = match prepare_snapshot(project.document(), sample_rate) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("schedule rejected: {error}");
            return ExitCode::FAILURE;
        }
    };
    print_schedule_summary(project.document(), &snapshot);
    let engine = match SineEngine::new(Arc::new(snapshot), maximum_voices) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("cannot create synth engine: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mode = if looping {
        PlaybackMode::Loop
    } else {
        PlaybackMode::Once
    };
    let renderer = match RealtimeRenderer::new(engine, mode) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("cannot create realtime transport: {error}");
            return ExitCode::FAILURE;
        }
    };
    let stop = StopToken::new();
    if looping {
        println!("looping playback; press Enter to stop");
        arm_enter_stop(stop.clone());
    }
    println!(
        "PLAY {} via {} ({}) @ {} Hz, {} frame block, {} voices",
        project.document().metadata.title,
        descriptor.backend,
        descriptor.implementation,
        descriptor.sample_rate,
        descriptor.block_frames,
        maximum_voices
    );
    let report = match output.play(renderer, stop) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("realtime playback failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "STOP {} block(s), {} output frame(s), {} engine frame(s), {} note start(s), {} stolen voice(s), {} underrun(s), {} completed loop(s){}",
        report.counters.blocks,
        report.counters.output_frames,
        report.counters.engine_frames,
        report.counters.started_notes,
        report.counters.stolen_voices,
        report.counters.underruns,
        report.counters.completed_loops,
        if report.stopped { ", requested" } else { "" }
    );
    ExitCode::SUCCESS
}

fn arm_enter_stop(stop: StopToken) {
    thread::spawn(move || {
        let mut line = String::new();
        let _ = io::stdin().read_line(&mut line);
        stop.request_stop();
    });
}

fn check_project(project: PathBuf) -> ExitCode {
    match load_project(&project) {
        Ok(project) => {
            print_summary(project.document());
            ExitCode::SUCCESS
        }
        Err(diagnostics) => {
            print_diagnostics(&diagnostics);
            ExitCode::FAILURE
        }
    }
}

fn probe_project(
    project: PathBuf,
    sample_rate: u32,
    block_frames: usize,
    maximum_voices: usize,
) -> ExitCode {
    let project = match load_project(&project) {
        Ok(project) => project,
        Err(diagnostics) => {
            print_diagnostics(&diagnostics);
            return ExitCode::FAILURE;
        }
    };
    let sample_rate = match SampleRate::new(sample_rate) {
        Ok(sample_rate) => sample_rate,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let snapshot = match prepare_snapshot(project.document(), sample_rate) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("schedule rejected: {error}");
            return ExitCode::FAILURE;
        }
    };
    print_schedule_summary(project.document(), &snapshot);

    let mut engine = match SineEngine::new(Arc::new(snapshot), maximum_voices) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("cannot create synth engine: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut backend = match HeadlessBackend::new(block_frames) {
        Ok(backend) => backend,
        Err(error) => {
            eprintln!("cannot create headless backend: {error}");
            return ExitCode::FAILURE;
        }
    };
    let report = match backend.run_to_end(&mut engine) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("headless synthesis failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "HEADLESS {} frame(s), peak {:.6}, rms {:.6}, started {} note(s), stolen {} voice(s), checksum {:016x}",
        report.frames,
        report.peak,
        report.rms,
        report.started_notes,
        report.stolen_voices,
        report.checksum
    );
    ExitCode::SUCCESS
}

fn print_schedule_summary(document: &ProjectDocument, snapshot: &ExecutionSnapshot) {
    println!(
        "SCHEDULE {} ({}) @ {} — {} note(s), frames {}..{}",
        document.metadata.title,
        document.metadata.id,
        snapshot.sample_rate(),
        snapshot.notes().len(),
        snapshot.first_frame().unwrap_or(0),
        snapshot.end_frame().unwrap_or(0)
    );
    if let Some(first) = snapshot.notes().first() {
        println!(
            "first {}: {}..{}, {:.6} Hz",
            first.event_id(),
            first.start_frame(),
            first.end_frame(),
            first.frequency_hz()
        );
    }
    if let Some(last) = snapshot.notes().iter().max_by_key(|note| note.end_frame()) {
        println!(
            "last  {}: {}..{}, {:.6} Hz",
            last.event_id(),
            last.start_frame(),
            last.end_frame(),
            last.frequency_hz()
        );
    }
}

fn watch_project(project: PathBuf, poll_ms: u64) -> ExitCode {
    let mut watcher = match ProjectWatcher::new(&project) {
        Ok(watcher) => watcher,
        Err(diagnostics) => {
            print_diagnostics(&diagnostics);
            return ExitCode::FAILURE;
        }
    };
    print_summary(watcher.last_good().document());
    println!(
        "watching {} every {poll_ms} ms; invalid edits keep the last valid document",
        watcher.root().display()
    );

    loop {
        thread::sleep(Duration::from_millis(poll_ms));
        match watcher.poll() {
            ProjectWatchEvent::Unchanged => {}
            ProjectWatchEvent::Reloaded => {
                println!("project reloaded");
                print_summary(watcher.last_good().document());
            }
            ProjectWatchEvent::Rejected { diagnostics } => {
                print_diagnostics(&diagnostics);
                eprintln!("edit rejected; keeping the last valid document");
            }
        }
    }
}

fn print_summary(document: &ProjectDocument) {
    let note_count: usize = document
        .tracks
        .iter()
        .map(|track| track.notes().len())
        .sum();
    println!(
        "OK {} ({}) — {} tuning(s), {} clock(s), {} instrument(s), {} track(s), {} note event(s)",
        document.metadata.title,
        document.metadata.id,
        document.tunings.len(),
        document.clocks.len(),
        document.instruments.len(),
        document.tracks.len(),
        note_count
    );
}

fn print_diagnostics(diagnostics: &[Diagnostic]) {
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        if index > 0 {
            eprintln!();
        }
        eprintln!("{}", diagnostic.render());
    }
}

fn print_contracts() {
    let tuplet = Rational::new(1, 7).expect("constant fraction is valid");
    println!("project format: experimental v{EXPERIMENTAL_FORMAT_VERSION}");
    println!("musical time: exact rational values (example: {tuplet})");
    println!("pitch: tuning degree, ratio/cents offset, or exact hertz");
    println!("editor: external text editor with last-valid project watching");
    println!("scheduler: exact clock mapping rounded once per sample boundary");
    println!("synth: preallocated polyphonic sine voices with headless probing");
    println!("output: PipeWire-first stereo playback with JACK fallback");
    println!("transport: play once or loop with atomic stop request");
    println!("audio input: intentionally outside the product boundary");
    println!("built-in AI: intentionally absent");
}

#[cfg(test)]
mod tests {
    use super::{
        BackendKind, Command, DEFAULT_BLOCK_FRAMES, DEFAULT_MAXIMUM_VOICES,
        DEFAULT_POLL_MILLISECONDS, DEFAULT_SAMPLE_RATE, parse_command,
    };
    use std::path::PathBuf;

    fn arguments(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn no_arguments_opens_help() {
        assert_eq!(parse_command(&[]), Ok(Command::Help));
    }

    #[test]
    fn check_defaults_to_current_directory() {
        assert_eq!(
            parse_command(&arguments(&["check"])),
            Ok(Command::Check(PathBuf::from(".")))
        );
    }

    #[test]
    fn watch_accepts_project_and_poll_interval() {
        assert_eq!(
            parse_command(&arguments(&[
                "watch",
                "examples/first-pulse",
                "--poll-ms",
                "50"
            ])),
            Ok(Command::Watch {
                project: PathBuf::from("examples/first-pulse"),
                poll_ms: 50,
            })
        );
    }

    #[test]
    fn watch_has_a_safe_default_interval() {
        assert_eq!(
            parse_command(&arguments(&["watch"])),
            Ok(Command::Watch {
                project: PathBuf::from("."),
                poll_ms: DEFAULT_POLL_MILLISECONDS,
            })
        );
    }

    #[test]
    fn probe_defaults_are_explicit_and_headless() {
        assert_eq!(
            parse_command(&arguments(&["probe", "examples/first-pulse"])),
            Ok(Command::Probe {
                project: PathBuf::from("examples/first-pulse"),
                sample_rate: DEFAULT_SAMPLE_RATE,
                block_frames: DEFAULT_BLOCK_FRAMES,
                maximum_voices: DEFAULT_MAXIMUM_VOICES,
            })
        );
    }

    #[test]
    fn play_defaults_to_backend_owned_geometry() {
        assert_eq!(
            parse_command(&arguments(&["play", "examples/first-pulse"])),
            Ok(Command::Play {
                project: PathBuf::from("examples/first-pulse"),
                backend: BackendKind::Auto,
                sample_rate: None,
                block_frames: None,
                maximum_voices: DEFAULT_MAXIMUM_VOICES,
                looping: false,
            })
        );
    }

    #[test]
    fn play_accepts_backend_geometry_and_looping() {
        assert_eq!(
            parse_command(&arguments(&[
                "play",
                "--backend",
                "jack",
                "--sample-rate",
                "48000",
                "--block-size",
                "512",
                "--voices",
                "31",
                "--loop"
            ])),
            Ok(Command::Play {
                project: PathBuf::from("."),
                backend: BackendKind::Jack,
                sample_rate: Some(48_000),
                block_frames: Some(512),
                maximum_voices: 31,
                looping: true,
            })
        );
    }

    #[test]
    fn play_rejects_unknown_backend_and_zero_geometry() {
        assert!(parse_command(&arguments(&["play", "--backend", "alsa"])).is_err());
        assert!(parse_command(&arguments(&["play", "--sample-rate", "0"])).is_err());
        assert!(parse_command(&arguments(&["play", "--block-size", "0"])).is_err());
    }

    #[test]
    fn probe_accepts_audio_geometry_without_opening_a_device() {
        assert_eq!(
            parse_command(&arguments(&[
                "probe",
                "--sample-rate",
                "44100",
                "--block-size",
                "127",
                "--voices",
                "23"
            ])),
            Ok(Command::Probe {
                project: PathBuf::from("."),
                sample_rate: 44_100,
                block_frames: 127,
                maximum_voices: 23,
            })
        );
    }

    #[test]
    fn probe_rejects_zero_geometry() {
        assert!(parse_command(&arguments(&["probe", "--voices", "0"])).is_err());
        assert!(parse_command(&arguments(&["probe", "--block-size", "0"])).is_err());
        assert!(parse_command(&arguments(&["probe", "--sample-rate", "0"])).is_err());
    }

    #[test]
    fn normative_project_has_the_documented_sample_schedule() {
        let project_root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/first-pulse");
        let project = mcore_project::load_project(project_root).expect("example must load");
        let snapshot = mcore_scheduler::prepare_snapshot(
            project.document(),
            mcore_scheduler::SampleRate::new(48_000).expect("valid sample rate"),
        )
        .expect("example must schedule");

        assert_eq!(snapshot.notes().len(), 28);
        assert_eq!(snapshot.first_frame(), Some(8_000));
        assert_eq!(snapshot.end_frame(), Some(302_000));
        assert_eq!(snapshot.notes()[0].start_frame(), 8_000);
        assert_eq!(snapshot.notes()[0].end_frame(), 16_400);
        assert!((snapshot.notes()[0].frequency_hz() - 440.0).abs() < 1e-9);
    }

    #[test]
    fn unknown_command_is_not_silently_accepted() {
        assert!(parse_command(&arguments(&["render"])).is_err());
    }
}
