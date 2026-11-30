mod analysis;

use mcore_application::Application;
use mcore_assets::{AssetCatalog, load_and_prepare};
use mcore_audio::{
    BackendKind, CaptureConfig, CaptureProcessor, OutputRequest, PlaybackMode, RealtimeRenderer,
    StopToken, open_output,
};
use mcore_domain::{
    AudioAssetId, BusId, ClockId, EXPERIMENTAL_FORMAT_VERSION, ParameterKind, ProjectDocument,
    Rational,
};
use mcore_editor::{EditorOptions, serve};
use mcore_engine::{HeadlessBackend, SineEngine};
use mcore_live::{LiveEvent, LiveSession, LiveStartError, ReloadPolicy};
use mcore_plugin::{PreparedPluginGraph, load_and_prepare as load_plugins};
use mcore_project::{Diagnostic, LoadedProject, ProjectWatchEvent, ProjectWatcher, load_project};
use mcore_render::{WavEncoding, WavRenderOptions, render_snapshot_to_wav};
use mcore_scheduler::{
    ExecutionSnapshot, SampleRate, prepare_snapshot_with_assets_plugins_spatial_for_route,
};
use mcore_spatial::{PreparedSpatialScene, SpatialScene, load as load_spatial};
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
  mcore analyze [PROJECT] [OPTIONS]   Native audio metrics and optional assertions (JSON)
  mcore check [PROJECT] [--json]        Parse and validate a project folder
  mcore describe [TOPIC] [--json]       Discover language constructs (JSON)
  mcore capture-loop [PROJECT] [OPTIONS] Capture an internal bus and loop it live
  mcore editor [PROJECT] [OPTIONS]      Open the local Pattern + editable 3D editor
  mcore live [PROJECT] [OPTIONS]        Play and apply external-editor changes
  mcore play [PROJECT] [OPTIONS]        Play through PipeWire or JACK
  mcore probe [PROJECT] [OPTIONS]       Schedule and run the headless synth
  mcore render [PROJECT] [OPTIONS]      Render the project to a decoded WAV file
  mcore watch [PROJECT] [--poll-ms N]   Watch external-editor changes
  mcore contracts                       Show fixed product contracts
  mcore --version                       Show the program version
  mcore --help                          Show this help

Probe options:
  --route NAME       Select an arrangement trajectory (default: graph default)
  --sample-rate N    Frames per second (default: 48000)
  --block-size N     Headless processing block (default: 256)
  --voices N         Preallocated sine voices (default: 64)

Capture-loop options:
  --bus NAME         Post-fader source bus (default: master)
  --return-bus NAME  Bus receiving the in-memory loop (default: master)
  --clock NAME       Clock used for --beats (default: arrangement/root clock)
  --beats N[/D]      Capture length in beats (default: 4)
  --route NAME       Select an arrangement trajectory (default: graph default)
  --output PATH      Atomically save a project-relative float32 WAV after stop
  --force            Replace an existing capture WAV
  --backend NAME     auto, pipewire, or jack (default: auto)
  --sample-rate N    Requested rate; PipeWire default is 48000
  --block-size N     Requested block; PipeWire default is 256
  --voices N         Preallocated sine voices (default: 64)

Render options:
  --route NAME       Select an arrangement trajectory (default: graph default)
  --output PATH      Output file (default: PROJECT/render.wav)
  --format NAME      float32 or pcm16 (default: float32)
  --sample-rate N    Frames per second (default: 48000)
  --block-size N     DSP and feedback block size (default: 256)
  --voices N         Preallocated sine voices (default: 64)
  --tail-frames N    Extra mixer-tail frames after the timeline (default: 0)
  --force            Atomically replace an existing WAV

Play options:
  --route NAME       Select an arrangement trajectory (default: graph default)
  --backend NAME     auto, pipewire, or jack (default: auto)
  --sample-rate N    Requested rate; PipeWire default is 48000
  --block-size N     Requested block; PipeWire default is 256
  --voices N         Preallocated sine voices (default: 64)
  --loop             Repeat until Enter is pressed

Live options:
  --route NAME       Select an arrangement trajectory and keep it on reload
  --backend NAME     auto, pipewire, or jack (default: auto)
  --sample-rate N    Requested rate; PipeWire default is 48000
  --block-size N     Requested block; PipeWire default is 256
  --voices N         Preallocated sine voices (default: 64)
  --poll-ms N        File polling interval (default: 250)
  --apply BOUNDARY   block, beat[:CLOCK], bar[:CLOCK], or cycle:CLOCK
                     (default: bar of the first root clock)

Analysis options:
  --json              JSON output (default)
  --assert            Evaluate project assertions.mcore
  --range As..Bs      Analyze selected seconds (up to 3 decimals)
  --tail-frames N     Include N frames after timeline
  --route, --sample-rate, --block-size, --voices as for probe

Editor options:
  --port N           Local HTTP port (default: 3210)
  --no-open          Do not launch xdg-open automatically

PROJECT defaults to the current directory. JACK owns its server geometry, so
explicit rate/block requests must match it. Probe and render never open an
audio device.
";

#[derive(Clone, Debug, Eq, PartialEq)]
enum Command {
    CaptureLoop {
        project: PathBuf,
        route: Option<String>,
        source_bus: String,
        return_bus: String,
        clock: Option<String>,
        beats: Rational,
        output: Option<PathBuf>,
        overwrite: bool,
        backend: BackendKind,
        sample_rate: Option<u32>,
        block_frames: Option<usize>,
        maximum_voices: usize,
    },
    Analyze {
        project: PathBuf,
        route: Option<String>,
        sample_rate: u32,
        block_frames: usize,
        maximum_voices: usize,
        options: analysis::Options,
    },
    Check(PathBuf),
    CheckJson(PathBuf),
    Describe(Option<String>),
    Contracts,
    Editor {
        project: PathBuf,
        port: u16,
        open_browser: bool,
    },
    Help,
    Live {
        project: PathBuf,
        route: Option<String>,
        backend: BackendKind,
        sample_rate: Option<u32>,
        block_frames: Option<usize>,
        maximum_voices: usize,
        poll_ms: u64,
        policy: ReloadPolicy,
    },
    Play {
        project: PathBuf,
        route: Option<String>,
        backend: BackendKind,
        sample_rate: Option<u32>,
        block_frames: Option<usize>,
        maximum_voices: usize,
        looping: bool,
    },
    Probe {
        project: PathBuf,
        route: Option<String>,
        sample_rate: u32,
        block_frames: usize,
        maximum_voices: usize,
    },
    Render {
        project: PathBuf,
        route: Option<String>,
        output: Option<PathBuf>,
        encoding: WavEncoding,
        sample_rate: u32,
        block_frames: usize,
        maximum_voices: usize,
        tail_frames: u64,
        overwrite: bool,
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
        "capture-loop" => parse_capture_loop(&arguments[1..]),
        "editor" => parse_editor(&arguments[1..]),
        "describe" => {
            let topics: Vec<_> = arguments[1..]
                .iter()
                .filter(|arg| *arg != "--json")
                .collect();
            match topics.as_slice() {
                [] => Ok(Command::Describe(None)),
                [topic] if !topic.starts_with('-') => Ok(Command::Describe(Some((*topic).clone()))),
                _ => Err("describe accepts one optional TOPIC and --json".to_owned()),
            }
        }
        "check" if arguments[1..].iter().any(|arg| arg == "--json") => {
            let paths: Vec<_> = arguments[1..]
                .iter()
                .filter(|arg| *arg != "--json")
                .collect();
            match paths.as_slice() {
                [] => Ok(Command::CheckJson(PathBuf::from("."))),
                [path] => Ok(Command::CheckJson(PathBuf::from(path.as_str()))),
                _ => Err("check accepts at most one PROJECT argument".to_owned()),
            }
        }
        "check" => match arguments.get(1..) {
            Some([]) => Ok(Command::Check(PathBuf::from("."))),
            Some([project]) => Ok(Command::Check(PathBuf::from(project))),
            _ => Err("check accepts at most one PROJECT argument".to_owned()),
        },
        "live" => parse_live(&arguments[1..]),
        "play" => parse_play(&arguments[1..]),
        "analyze" => analysis::parse(&arguments[1..]),
        "probe" => parse_probe(&arguments[1..]),
        "render" => parse_render(&arguments[1..]),
        "watch" => parse_watch(&arguments[1..]),
        other => Err(format!("unknown command {other:?}")),
    }
}

fn parse_capture_loop(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut route = None;
    let mut source_bus = "master".to_owned();
    let mut return_bus = "master".to_owned();
    let mut source_bus_seen = false;
    let mut return_bus_seen = false;
    let mut clock = None;
    let mut beats = Rational::from_integer(4);
    let mut beats_seen = false;
    let mut output = None;
    let mut overwrite = false;
    let mut backend = BackendKind::Auto;
    let mut sample_rate = None;
    let mut block_frames = None;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--route" => {
                route = Some(parse_name_option(
                    arguments,
                    index,
                    "--route",
                    route.is_some(),
                )?);
                index += 2;
            }
            "--bus" => {
                source_bus = parse_name_option(arguments, index, "--bus", source_bus_seen)?;
                source_bus_seen = true;
                index += 2;
            }
            "--return-bus" => {
                return_bus = parse_name_option(arguments, index, "--return-bus", return_bus_seen)?;
                return_bus_seen = true;
                index += 2;
            }
            "--clock" => {
                clock = Some(parse_name_option(
                    arguments,
                    index,
                    "--clock",
                    clock.is_some(),
                )?);
                index += 2;
            }
            "--beats" => {
                if beats_seen {
                    return Err("--beats may only be specified once".to_owned());
                }
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--beats requires N or N/D".to_owned())?;
                beats = parse_positive_rational(raw, "--beats")?;
                beats_seen = true;
                index += 2;
            }
            "--output" => {
                if output.is_some() {
                    return Err("--output may only be specified once".to_owned());
                }
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--output requires a project-relative WAV path".to_owned())?;
                output = Some(PathBuf::from(raw));
                index += 2;
            }
            "--force" => {
                if overwrite {
                    return Err("--force may only be specified once".to_owned());
                }
                overwrite = true;
                index += 1;
            }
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
            option if option.starts_with('-') => {
                return Err(format!("unknown capture-loop option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "capture-loop accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }

    if overwrite && output.is_none() {
        return Err("--force requires --output".to_owned());
    }

    Ok(Command::CaptureLoop {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        route,
        source_bus,
        return_bus,
        clock,
        beats,
        output,
        overwrite,
        backend,
        sample_rate,
        block_frames,
        maximum_voices,
    })
}

fn parse_editor(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut port = 3210u16;
    let mut open_browser = true;
    let mut index = 0;
    while index < arguments.len() {
        match arguments[index].as_str() {
            "--port" => {
                port = parse_positive_option(arguments, index, "--port")?;
                index += 2;
            }
            "--no-open" => {
                if !open_browser {
                    return Err("--no-open may only be specified once".to_owned());
                }
                open_browser = false;
                index += 1;
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown editor option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "editor accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }
    Ok(Command::Editor {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        port,
        open_browser,
    })
}

fn parse_live(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut route = None;
    let mut backend = BackendKind::Auto;
    let mut sample_rate = None;
    let mut block_frames = None;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut poll_ms = DEFAULT_POLL_MILLISECONDS;
    let mut policy = ReloadPolicy::default();
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--route" => {
                route = Some(parse_name_option(
                    arguments,
                    index,
                    "--route",
                    route.is_some(),
                )?);
                index += 2;
            }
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
            "--poll-ms" => {
                poll_ms = parse_positive_option(arguments, index, "--poll-ms")?;
                index += 2;
            }
            "--apply" => {
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--apply requires a boundary".to_owned())?;
                policy = raw.parse()?;
                index += 2;
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown live option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "live accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }

    Ok(Command::Live {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        route,
        backend,
        sample_rate,
        block_frames,
        maximum_voices,
        poll_ms,
        policy,
    })
}

fn parse_play(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut route = None;
    let mut backend = BackendKind::Auto;
    let mut sample_rate = None;
    let mut block_frames = None;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut looping = false;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--route" => {
                route = Some(parse_name_option(
                    arguments,
                    index,
                    "--route",
                    route.is_some(),
                )?);
                index += 2;
            }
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
        route,
        backend,
        sample_rate,
        block_frames,
        maximum_voices,
        looping,
    })
}

fn parse_probe(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut route = None;
    let mut sample_rate = DEFAULT_SAMPLE_RATE;
    let mut block_frames = DEFAULT_BLOCK_FRAMES;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--route" => {
                route = Some(parse_name_option(
                    arguments,
                    index,
                    "--route",
                    route.is_some(),
                )?);
                index += 2;
            }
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
        route,
        sample_rate,
        block_frames,
        maximum_voices,
    })
}

fn parse_render(arguments: &[String]) -> Result<Command, String> {
    let mut project = None;
    let mut route = None;
    let mut output = None;
    let mut encoding = WavEncoding::Float32;
    let mut sample_rate = DEFAULT_SAMPLE_RATE;
    let mut block_frames = DEFAULT_BLOCK_FRAMES;
    let mut maximum_voices = DEFAULT_MAXIMUM_VOICES;
    let mut tail_frames = 0u64;
    let mut overwrite = false;
    let mut index = 0;

    while index < arguments.len() {
        match arguments[index].as_str() {
            "--route" => {
                route = Some(parse_name_option(
                    arguments,
                    index,
                    "--route",
                    route.is_some(),
                )?);
                index += 2;
            }
            "--output" => {
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--output requires a WAV path".to_owned())?;
                output = Some(PathBuf::from(raw));
                index += 2;
            }
            "--format" => {
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--format requires float32 or pcm16".to_owned())?;
                encoding = raw.parse()?;
                index += 2;
            }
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
            "--tail-frames" => {
                let raw = arguments
                    .get(index + 1)
                    .ok_or_else(|| "--tail-frames requires a non-negative integer".to_owned())?;
                tail_frames = raw
                    .parse()
                    .map_err(|_| format!("invalid --tail-frames value {raw:?}"))?;
                index += 2;
            }
            "--force" => {
                if overwrite {
                    return Err("--force may only be specified once".to_owned());
                }
                overwrite = true;
                index += 1;
            }
            option if option.starts_with('-') => {
                return Err(format!("unknown render option {option:?}"));
            }
            value if project.is_some() => {
                return Err(format!(
                    "render accepts at most one PROJECT argument; unexpected {value:?}"
                ));
            }
            value => {
                project = Some(PathBuf::from(value));
                index += 1;
            }
        }
    }

    Ok(Command::Render {
        project: project.unwrap_or_else(|| PathBuf::from(".")),
        route,
        output,
        encoding,
        sample_rate,
        block_frames,
        maximum_voices,
        tail_frames,
        overwrite,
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

fn parse_name_option(
    arguments: &[String],
    index: usize,
    option: &str,
    duplicate: bool,
) -> Result<String, String> {
    if duplicate {
        return Err(format!("{option} may only be specified once"));
    }
    let value = arguments
        .get(index + 1)
        .ok_or_else(|| format!("{option} requires a name"))?;
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("{option} requires a name"));
    }
    Ok(value.clone())
}

fn parse_positive_rational(raw: &str, option: &str) -> Result<Rational, String> {
    let value = if let Some((numerator, denominator)) = raw.split_once('/') {
        if denominator.contains('/') {
            return Err(format!("invalid {option} value {raw:?}"));
        }
        let numerator = numerator
            .parse::<i64>()
            .map_err(|_| format!("invalid {option} value {raw:?}"))?;
        let denominator = denominator
            .parse::<u64>()
            .map_err(|_| format!("invalid {option} value {raw:?}"))?;
        Rational::new(numerator, denominator)
            .map_err(|_| format!("invalid {option} value {raw:?}"))?
    } else {
        let integer = raw
            .parse::<i64>()
            .map_err(|_| format!("invalid {option} value {raw:?}"))?;
        Rational::from_integer(integer)
    };
    if !value.is_positive() {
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
        Command::CaptureLoop {
            project,
            route,
            source_bus,
            return_bus,
            clock,
            beats,
            output,
            overwrite,
            backend,
            sample_rate,
            block_frames,
            maximum_voices,
        } => {
            return capture_loop_project(
                project,
                route,
                source_bus,
                return_bus,
                clock,
                beats,
                output,
                overwrite,
                backend,
                sample_rate,
                block_frames,
                maximum_voices,
            );
        }
        Command::Analyze {
            project,
            route,
            sample_rate,
            block_frames,
            maximum_voices,
            options,
        } => {
            return analysis::run(
                project,
                route,
                sample_rate,
                block_frames,
                maximum_voices,
                options,
            );
        }
        Command::Check(project) => return check_project(project),
        Command::CheckJson(project) => return check_project_json(project),
        Command::Describe(topic) => {
            if let Some(description) = mcore_project::describe_language(topic.as_deref()) {
                println!("{description}");
            } else {
                eprintln!("unknown language topic");
                return ExitCode::FAILURE;
            }
        }
        Command::Editor {
            project,
            port,
            open_browser,
        } => return editor_project(project, port, open_browser),
        Command::Live {
            project,
            route,
            backend,
            sample_rate,
            block_frames,
            maximum_voices,
            poll_ms,
            policy,
        } => {
            return live_project(
                project,
                route,
                backend,
                sample_rate,
                block_frames,
                maximum_voices,
                poll_ms,
                policy,
            );
        }
        Command::Play {
            project,
            route,
            backend,
            sample_rate,
            block_frames,
            maximum_voices,
            looping,
        } => {
            return play_project(
                project,
                route,
                backend,
                sample_rate,
                block_frames,
                maximum_voices,
                looping,
            );
        }
        Command::Probe {
            project,
            route,
            sample_rate,
            block_frames,
            maximum_voices,
        } => {
            return probe_project(project, route, sample_rate, block_frames, maximum_voices);
        }
        Command::Render {
            project,
            route,
            output,
            encoding,
            sample_rate,
            block_frames,
            maximum_voices,
            tail_frames,
            overwrite,
        } => {
            return render_project(
                project,
                route,
                output,
                encoding,
                sample_rate,
                block_frames,
                maximum_voices,
                tail_frames,
                overwrite,
            );
        }
        Command::Watch { project, poll_ms } => return watch_project(project, poll_ms),
    }
    ExitCode::SUCCESS
}

#[allow(clippy::too_many_arguments)]
fn capture_loop_project(
    project_root: PathBuf,
    route: Option<String>,
    source_bus: String,
    return_bus: String,
    clock: Option<String>,
    beats: Rational,
    output_path: Option<PathBuf>,
    overwrite: bool,
    backend: BackendKind,
    requested_sample_rate: Option<u32>,
    requested_block_frames: Option<usize>,
    maximum_voices: usize,
) -> ExitCode {
    let project = match load_project(&project_root) {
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
    let snapshot = match prepare_loaded_project(
        &project,
        sample_rate,
        descriptor.block_frames,
        route.as_deref(),
    ) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            eprintln!("schedule rejected: {error}");
            return ExitCode::FAILURE;
        }
    };
    let source_bus = match parse_bus_id(&source_bus) {
        Ok(bus) => bus,
        Err(error) => {
            eprintln!("invalid --bus: {error}");
            return ExitCode::FAILURE;
        }
    };
    let return_bus = match parse_bus_id(&return_bus) {
        Ok(bus) => bus,
        Err(error) => {
            eprintln!("invalid --return-bus: {error}");
            return ExitCode::FAILURE;
        }
    };
    let source_bus_index = match snapshot.mixer().bus_index(&source_bus) {
        Some(index) => index,
        None => {
            eprintln!("capture source bus {source_bus} does not exist");
            return ExitCode::FAILURE;
        }
    };
    let return_bus_index = match snapshot.mixer().bus_index(&return_bus) {
        Some(index) => index,
        None => {
            eprintln!("capture return bus {return_bus} does not exist");
            return ExitCode::FAILURE;
        }
    };
    let clock_id = match resolve_capture_clock(project.document(), clock.as_deref()) {
        Ok(clock) => clock,
        Err(error) => {
            eprintln!("invalid capture clock: {error}");
            return ExitCode::FAILURE;
        }
    };
    let capture_frames = match snapshot.clock_duration_frames(&clock_id, beats) {
        Ok(frames) => match usize::try_from(frames) {
            Ok(frames) => frames,
            Err(_) => {
                eprintln!("capture length does not fit this platform");
                return ExitCode::FAILURE;
            }
        },
        Err(error) => {
            eprintln!("cannot resolve capture length: {error}");
            return ExitCode::FAILURE;
        }
    };
    let capture = match CaptureConfig::new(
        source_bus.clone(),
        source_bus_index,
        return_bus.clone(),
        return_bus_index,
        descriptor.sample_rate,
        capture_frames,
        snapshot.mixer().buses().len(),
    ) {
        Ok(config) => CaptureProcessor::new(config),
        Err(error) => {
            eprintln!("invalid capture configuration: {error}");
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
    let renderer = match RealtimeRenderer::with_capture(engine, PlaybackMode::Loop, capture) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("cannot create capture transport: {error}");
            return ExitCode::FAILURE;
        }
    };
    let stop = StopToken::new();
    println!(
        "CAPTURE {} from {} for {} beat(s) / {} frame(s), return to {} via {}",
        project.document().metadata.title,
        source_bus,
        beats,
        capture_frames,
        return_bus,
        descriptor.backend
    );
    println!(
        "capture starts now; its RAM loop joins the return bus immediately; press Enter to stop"
    );
    arm_enter_stop(stop.clone());
    let report = match output.play(renderer, stop) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("capture playback failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(captured) = report.captured else {
        eprintln!(
            "capture stopped before all {capture_frames} frames were recorded (recorded {})",
            report.counters.captured_frames
        );
        return ExitCode::FAILURE;
    };
    if let Some(relative_path) = output_path {
        match captured.write_project_wav(project.root(), &relative_path, overwrite) {
            Ok(path) => println!("CAPTURE WAV {}", path.display()),
            Err(error) => {
                eprintln!("cannot save captured loop: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    let checksum = captured.checksum();
    let frame_count = captured.frames().len();
    let prepared = match captured.into_prepared_asset(
        AudioAssetId::parse("asset:captured-loop").expect("fixed capture asset id"),
    ) {
        Ok(asset) => asset,
        Err(error) => {
            eprintln!("cannot materialize captured sampler asset: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "LOOP {} frame(s), played {} returned frame(s) / {} complete loop(s), sampler {} ready in memory, checksum {:016x}",
        frame_count,
        report.counters.looped_capture_frames,
        report.counters.completed_capture_loops,
        prepared.id(),
        checksum
    );
    ExitCode::SUCCESS
}

fn parse_bus_id(raw: &str) -> Result<BusId, mcore_domain::IdError> {
    if raw.starts_with("bus:") {
        BusId::parse(raw)
    } else {
        BusId::parse(format!("bus:{raw}"))
    }
}

fn parse_clock_id(raw: &str) -> Result<ClockId, mcore_domain::IdError> {
    if raw.starts_with("clock:") {
        ClockId::parse(raw)
    } else {
        ClockId::parse(format!("clock:{raw}"))
    }
}

fn resolve_capture_clock(document: &ProjectDocument, raw: Option<&str>) -> Result<ClockId, String> {
    if let Some(raw) = raw {
        let clock = parse_clock_id(raw).map_err(|error| error.to_string())?;
        if document
            .clocks
            .iter()
            .any(|candidate| candidate.id() == &clock)
        {
            return Ok(clock);
        }
        return Err(format!("clock {clock} does not exist"));
    }
    if let Some(arrangement) = &document.arrangement {
        return Ok(arrangement.clock().clone());
    }
    document
        .clocks
        .iter()
        .find(|clock| clock.relation().is_none())
        .or_else(|| document.clocks.first())
        .map(|clock| clock.id().clone())
        .ok_or_else(|| "project has no clocks".to_owned())
}

fn editor_project(project: PathBuf, port: u16, open_browser: bool) -> ExitCode {
    let application = match Application::open(&project) {
        Ok(application) => application,
        Err(error) => {
            eprintln!("cannot open editor project: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!("MCORE editor: http://127.0.0.1:{port}/");
    println!("the server is local-only; press Ctrl+C to stop");
    match serve(application, EditorOptions { port, open_browser }) {
        Ok(report) => {
            println!(
                "editor stopped after {} request(s); last state {}",
                report.requests,
                if report.saved { "saved" } else { "unsaved" }
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("editor failed: {error}");
            ExitCode::FAILURE
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn live_project(
    project: PathBuf,
    route: Option<String>,
    backend: BackendKind,
    requested_sample_rate: Option<u32>,
    requested_block_frames: Option<usize>,
    maximum_voices: usize,
    poll_ms: u64,
    policy: ReloadPolicy,
) -> ExitCode {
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
    let stop = StopToken::new();
    let mut session = match LiveSession::start(
        &project,
        sample_rate,
        descriptor.block_frames,
        route.clone(),
        policy,
        Duration::from_millis(poll_ms),
        stop.clone(),
    ) {
        Ok(session) => session,
        Err(LiveStartError::Project(diagnostics)) => {
            print_diagnostics(&diagnostics);
            return ExitCode::FAILURE;
        }
        Err(error) => {
            eprintln!("cannot start live session: {error}");
            return ExitCode::FAILURE;
        }
    };
    print_schedule_summary(
        session.initial_project().document(),
        session.initial_snapshot(),
    );
    let engine = match SineEngine::new(Arc::clone(session.initial_snapshot()), maximum_voices) {
        Ok(engine) => engine,
        Err(error) => {
            eprintln!("cannot create synth engine: {error}");
            return ExitCode::FAILURE;
        }
    };
    let renderer = match RealtimeRenderer::with_reload(
        engine,
        PlaybackMode::Loop,
        session.take_reload_receiver(),
    ) {
        Ok(renderer) => renderer,
        Err(error) => {
            eprintln!("cannot create live transport: {error}");
            return ExitCode::FAILURE;
        }
    };
    let events = session.take_events();
    let logger = thread::spawn(move || log_live_events(events));

    println!(
        "LIVE {} via {} ({}) @ {} Hz, {} frame block, {} voices; apply {}; poll {} ms",
        session.initial_project().document().metadata.title,
        descriptor.backend,
        descriptor.implementation,
        descriptor.sample_rate,
        descriptor.block_frames,
        maximum_voices,
        session.boundary(),
        poll_ms
    );
    println!("edit the project in an external editor; press Enter to stop");
    arm_enter_stop(stop.clone());

    let playback = output.play(renderer, stop.clone());
    stop.request_stop();
    let worker = session.finish();
    let logger_result = logger.join();

    if let Err(error) = worker {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    if logger_result.is_err() {
        eprintln!("live diagnostic thread panicked");
        return ExitCode::FAILURE;
    }
    let report = match playback {
        Ok(report) => report,
        Err(error) => {
            eprintln!("live playback failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "STOP {} block(s), {} output frame(s), {} note start(s), {} reload(s), {} boundary fallback(s), {} feedback clamp(s), {} underrun(s), {} completed loop(s){}",
        report.counters.blocks,
        report.counters.output_frames,
        report.counters.started_notes,
        report.counters.applied_reloads,
        report.counters.boundary_fallbacks,
        report.counters.feedback_clamps,
        report.counters.underruns,
        report.counters.completed_loops,
        if report.stopped { ", requested" } else { "" }
    );
    ExitCode::SUCCESS
}

fn log_live_events(events: std::sync::mpsc::Receiver<LiveEvent>) {
    for event in events {
        match event {
            LiveEvent::Compiled {
                generation,
                note_count,
            } => println!("LIVE compiled generation {generation}: {note_count} note(s)"),
            LiveEvent::Prepared {
                generation,
                note_count,
                boundary,
            } => println!(
                "LIVE prepared generation {generation}: {note_count} note(s), waiting for {boundary}"
            ),
            LiveEvent::Applied {
                generation,
                frame,
                boundary_fallback,
            } => {
                println!("LIVE applied generation {generation} at frame {frame}");
                if boundary_fallback {
                    eprintln!(
                        "LIVE boundary metadata was unavailable; generation {generation} used the next block"
                    );
                }
            }
            LiveEvent::Superseded { generation } => {
                println!("LIVE superseded pending generation {generation} with a newer valid edit")
            }
            LiveEvent::SourceRejected { diagnostics } => {
                print_diagnostics(&diagnostics);
                eprintln!("LIVE edit rejected; the active snapshot keeps playing");
            }
            LiveEvent::ScheduleRejected { reason } => {
                eprintln!("LIVE edit rejected by scheduler: {reason}");
                eprintln!("LIVE the active snapshot keeps playing");
            }
            LiveEvent::Stopped => {}
        }
    }
}

fn play_project(
    project: PathBuf,
    route: Option<String>,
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
    let snapshot = match prepare_loaded_project(
        &project,
        sample_rate,
        descriptor.block_frames,
        route.as_deref(),
    ) {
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
        "STOP {} block(s), {} output frame(s), {} engine frame(s), {} note start(s), {} stolen voice(s), {} feedback clamp(s), plugin processed/bypassed/failed {}/{}/{}, {} underrun(s), {} completed loop(s){}",
        report.counters.blocks,
        report.counters.output_frames,
        report.counters.engine_frames,
        report.counters.started_notes,
        report.counters.stolen_voices,
        report.counters.feedback_clamps,
        report.counters.plugin_processed_nodes,
        report.counters.plugin_bypassed_nodes,
        report.counters.plugin_failed_nodes,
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

fn check_project_json(path: PathBuf) -> ExitCode {
    let diagnostics = match load_project(&path) {
        Err(diagnostics) => diagnostics,
        Ok(project) => {
            let errors = [
                AssetCatalog::load(project.root(), project.document())
                    .err()
                    .map(|error| ("MCLI001", error.to_string())),
                load_plugins(project.root())
                    .err()
                    .map(|error| ("MCLI002", error.to_string())),
                load_spatial(project.root())
                    .err()
                    .map(|error| ("MCLI003", error.to_string())),
            ];
            errors
                .into_iter()
                .flatten()
                .map(|(code, message)| {
                    Diagnostic::file_error(path.display().to_string(), code, message)
                })
                .collect()
        }
    };
    let ok = diagnostics.is_empty();
    let items = diagnostics
        .iter()
        .map(Diagnostic::to_json)
        .collect::<Vec<_>>()
        .join(",");
    println!(r#"{{"schema_version":1,"ok":{ok},"diagnostics":[{items}]}}"#);
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn check_project(project: PathBuf) -> ExitCode {
    match load_project(&project) {
        Ok(project) => {
            if let Err(error) = AssetCatalog::load(project.root(), project.document()) {
                eprintln!("audio assets rejected: {error}");
                return ExitCode::FAILURE;
            }
            let plugins = match load_plugins(project.root()) {
                Ok(plugins) => plugins,
                Err(error) => {
                    eprintln!("plugin graph rejected: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let spatial = match load_spatial(project.root()) {
                Ok(spatial) => spatial,
                Err(error) => {
                    eprintln!("spatial scene rejected: {error}");
                    return ExitCode::FAILURE;
                }
            };
            print_summary(project.document());
            print_plugin_graph(&plugins);
            print_spatial_manifest(&spatial);
            ExitCode::SUCCESS
        }
        Err(diagnostics) => {
            print_diagnostics(&diagnostics);
            ExitCode::FAILURE
        }
    }
}

fn prepare_loaded_project(
    project: &LoadedProject,
    sample_rate: SampleRate,
    block_frames: usize,
    route: Option<&str>,
) -> Result<ExecutionSnapshot, String> {
    let assets = load_and_prepare(project.root(), project.document(), sample_rate.get())
        .map_err(|error| format!("audio assets rejected: {error}"))?;
    let plugins =
        load_plugins(project.root()).map_err(|error| format!("plugin graph rejected: {error}"))?;
    let spatial =
        load_spatial(project.root()).map_err(|error| format!("spatial scene rejected: {error}"))?;
    prepare_snapshot_with_assets_plugins_spatial_for_route(
        project.document(),
        sample_rate,
        block_frames,
        assets,
        plugins,
        spatial,
        route,
    )
    .map_err(|error| error.to_string())
}

fn probe_project(
    project: PathBuf,
    route: Option<String>,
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
    let snapshot =
        match prepare_loaded_project(&project, sample_rate, block_frames, route.as_deref()) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                eprintln!("schedule rejected: {error}");
                return ExitCode::FAILURE;
            }
        };
    print_schedule_summary(project.document(), &snapshot);

    let mut engine = match SineEngine::new_offline(Arc::new(snapshot), maximum_voices) {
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
        "HEADLESS {} frame(s), {} channel(s), peak {:.6}, rms {:.6}, started {} note(s), stolen {} voice(s), feedback clamp(s) {}, plugin processed/bypassed/failed {}/{}/{}, checksum {:016x}",
        report.frames,
        report.output_channels,
        report.peak,
        report.rms,
        report.started_notes,
        report.stolen_voices,
        report.feedback_clamps,
        report.plugin_processed_nodes,
        report.plugin_bypassed_nodes,
        report.plugin_failed_nodes,
        report.checksum
    );
    ExitCode::SUCCESS
}

#[allow(clippy::too_many_arguments)]
fn render_project(
    project_root: PathBuf,
    route: Option<String>,
    output: Option<PathBuf>,
    encoding: WavEncoding,
    sample_rate: u32,
    block_frames: usize,
    maximum_voices: usize,
    tail_frames: u64,
    overwrite: bool,
) -> ExitCode {
    let project = match load_project(&project_root) {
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
    let snapshot =
        match prepare_loaded_project(&project, sample_rate, block_frames, route.as_deref()) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                eprintln!("schedule rejected: {error}");
                return ExitCode::FAILURE;
            }
        };
    print_schedule_summary(project.document(), &snapshot);

    let output = output.unwrap_or_else(|| project_root.join("render.wav"));
    let options = match WavRenderOptions::new(encoding, maximum_voices, tail_frames, overwrite) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("invalid offline render configuration: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "RENDER {} -> {} ({}, {} Hz, {} frame block, {} voices, {} tail frames)",
        project.document().metadata.title,
        output.display(),
        encoding,
        sample_rate.get(),
        block_frames,
        maximum_voices,
        tail_frames
    );
    let report = match render_snapshot_to_wav(Arc::new(snapshot), &output, options) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("offline WAV render failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "WAV {} frame(s), {} channel(s), {} byte(s), peak {:.6}, rms {:.6}, overload {} sample(s), clipped {} sample(s), started {} note(s), stolen {} voice(s), feedback clamp(s) {}, plugin processed/bypassed/failed {}/{}/{}, checksum {:016x}",
        report.output_frames,
        report.output_channels,
        report.file_bytes,
        report.peak,
        report.rms,
        report.overload_samples,
        report.clipped_samples,
        report.started_notes,
        report.stolen_voices,
        report.feedback_clamps,
        report.plugin_processed_nodes,
        report.plugin_bypassed_nodes,
        report.plugin_failed_nodes,
        report.audio_checksum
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
    println!(
        "MIXER {} bus(es), {} route(s), {} numeric parameter(s), {} automation lane(s), {} delayed frame(s)",
        snapshot.mixer().buses().len(),
        snapshot.mixer().routes().len(),
        snapshot.mixer().parameters().len(),
        snapshot.mixer().automation().len(),
        snapshot.mixer().total_delay_frames()
    );
    print_plugin_graph(snapshot.plugins());
    print_prepared_spatial_scene(snapshot.spatial());
    if let Some(arrangement) = snapshot.arrangement() {
        println!(
            "ARRANGEMENT {} route {:?}, {} section visit(s)",
            arrangement.id(),
            arrangement.route(),
            arrangement.visits().len()
        );
        for visit in arrangement.visits() {
            println!(
                "  #{} {}: {}..{}",
                visit.visit_index(),
                visit.section_id(),
                visit.start_frame(),
                visit.end_frame()
            );
        }
    }
    for parameter in snapshot.mixer().parameters() {
        let kind = match parameter.kind() {
            ParameterKind::Gain => "gain",
            ParameterKind::Pan => "pan",
        };
        println!(
            "  {} {}.{kind} = {:.6}",
            parameter.index(),
            parameter.bus_id(),
            parameter.base()
        );
    }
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

fn print_spatial_manifest(scene: &SpatialScene) {
    if !scene.is_explicit() {
        println!("SPATIAL stereo passthrough; spatial.mcore absent");
        return;
    }
    println!(
        "SPATIAL {} decoder, {} source(s)",
        scene.decoder(),
        scene.sources().len()
    );
    for source in scene.sources() {
        println!(
            "  {}: {} azimuth={:.3} elevation={:.3} gain={:.3}",
            source.name(),
            source.bus(),
            source.azimuth_degrees(),
            source.elevation_degrees(),
            source.gain()
        );
    }
}

fn print_prepared_spatial_scene(scene: &PreparedSpatialScene) {
    if scene.is_passthrough() {
        println!("SPATIAL stereo passthrough, 2 channel(s)");
        return;
    }
    println!(
        "SPATIAL {} decoder, {} source(s), {} channel(s): {}",
        scene.decoder(),
        scene.sources().len(),
        scene.output_channels(),
        scene.channel_labels().join(", ")
    );
    for source in scene.sources() {
        println!(
            "  {}: {} -> bus index {}",
            source.name(),
            source.bus(),
            source.bus_index()
        );
    }
}

fn print_plugin_graph(graph: &PreparedPluginGraph) {
    println!("PLUGINS {} prepared node(s)", graph.nodes().len());
    for node in graph.nodes() {
        let availability = if node.present_at_prepare() {
            "present"
        } else {
            "missing; fail-open bypass"
        };
        println!(
            "  {}: {} {} [{}; precision={}]",
            node.name(),
            node.format(),
            node.library_path().display(),
            availability,
            node.note_precision()
        );
    }
    for notice in graph.precision_notices() {
        eprintln!(
            "warning: plugin {:?} uses {}; microtonal_loss={}, timing_loss={}",
            notice.plugin_name,
            notice.note_precision,
            notice.loses_microtonal_precision,
            notice.loses_sample_timing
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
        "OK {} ({}) — {} tuning(s), {} clock(s), {} instrument(s), {} bus(es), {} send(s), {} automation lane(s), {} track(s), {} note event(s)",
        document.metadata.title,
        document.metadata.id,
        document.tunings.len(),
        document.clocks.len(),
        document.instruments.len(),
        document.buses.len(),
        document.sends.len(),
        document.automation.len(),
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
    println!("editor: text, Pattern, and editable 3D views over one application API");
    println!("scheduler: exact clock mapping rounded once per sample boundary");
    println!("engine: preallocated sine and one-shot sampler voices with headless probing");
    println!("output: PipeWire-first 2/4/6-channel playback with stereo JACK fallback");
    println!("transport: play once or loop with atomic stop request");
    println!("live reload: background compile with block/beat/bar/cycle handoff");
    println!("mixer: numeric gain/pan parameters, groups, sends, and delayed feedback");
    println!("automation: additive linear lanes prepared in sample time");
    println!("offline render: atomic decoded WAV export in float32 or pcm16");
    println!("audio assets: project-local WAV decoded and resampled before audio runtime");
    println!("materialization: explicit events preserve source IDs and leave generators intact");
    println!("arrangement: one finite validated graph resolved before the audio callback");
    println!("bus capture: preallocated post-fader RAM loop with off-callback WAV publication");
    println!(
        "plugins: prepared post-master graph with isolated CLAP processes and fail-open bypass"
    );
    println!("spatial: prepared post-fader bus scene with FOA encode and explicit output decoder");
    println!("3D view: project-local mappings edit the same materialized event IDs");
    println!("audio input: intentionally outside the product boundary");
    println!("built-in AI: intentionally absent");
}

#[cfg(test)]
mod tests {
    use super::{
        BackendKind, Command, DEFAULT_BLOCK_FRAMES, DEFAULT_MAXIMUM_VOICES,
        DEFAULT_POLL_MILLISECONDS, DEFAULT_SAMPLE_RATE, Rational, ReloadPolicy, parse_command,
        prepare_loaded_project,
    };
    use mcore_domain::ClockId;
    use mcore_render::WavEncoding;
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
    fn editor_defaults_to_local_port_and_opens_the_browser() {
        assert_eq!(
            parse_command(&arguments(&["editor"])),
            Ok(Command::Editor {
                project: PathBuf::from("."),
                port: 3210,
                open_browser: true,
            })
        );
    }

    #[test]
    fn editor_accepts_project_port_and_no_open() {
        assert_eq!(
            parse_command(&arguments(&[
                "editor",
                "examples/first-pulse",
                "--port",
                "4567",
                "--no-open",
            ])),
            Ok(Command::Editor {
                project: PathBuf::from("examples/first-pulse"),
                port: 4567,
                open_browser: false,
            })
        );
        assert!(parse_command(&arguments(&["editor", "--port", "0"])).is_err());
        assert!(parse_command(&arguments(&["editor", "--no-open", "--no-open"])).is_err());
    }

    #[test]
    fn capture_loop_parses_bus_clock_length_route_and_safe_output_intent() {
        assert_eq!(
            parse_command(&arguments(&[
                "capture-loop",
                "examples/nonlinear-pulse",
                "--bus",
                "music",
                "--return-bus",
                "master",
                "--clock",
                "main",
                "--beats",
                "3/2",
                "--route",
                "sparse",
                "--output",
                "captured-loop.wav",
                "--force",
                "--backend",
                "pipewire",
                "--sample-rate",
                "48000",
                "--block-size",
                "128",
                "--voices",
                "32",
            ])),
            Ok(Command::CaptureLoop {
                project: PathBuf::from("examples/nonlinear-pulse"),
                route: Some("sparse".to_owned()),
                source_bus: "music".to_owned(),
                return_bus: "master".to_owned(),
                clock: Some("main".to_owned()),
                beats: Rational::new(3, 2).expect("fraction"),
                output: Some(PathBuf::from("captured-loop.wav")),
                overwrite: true,
                backend: BackendKind::PipeWire,
                sample_rate: Some(48_000),
                block_frames: Some(128),
                maximum_voices: 32,
            })
        );
        assert!(parse_command(&arguments(&["capture-loop", "--beats", "0"])).is_err());
        assert!(parse_command(&arguments(&["capture-loop", "--beats", "1/0"])).is_err());
        assert!(parse_command(&arguments(&["capture-loop", "--force"])).is_err());
        assert!(
            parse_command(&arguments(&[
                "capture-loop",
                "--beats",
                "1",
                "--beats",
                "2",
            ]))
            .is_err()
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
                route: None,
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
                route: None,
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
                "--route",
                "full",
                "--loop"
            ])),
            Ok(Command::Play {
                project: PathBuf::from("."),
                route: Some("full".to_owned()),
                backend: BackendKind::Jack,
                sample_rate: Some(48_000),
                block_frames: Some(512),
                maximum_voices: 31,
                looping: true,
            })
        );
    }

    #[test]
    fn live_defaults_to_bar_boundary_and_continuous_looping() {
        assert_eq!(
            parse_command(&arguments(&["live", "examples/first-pulse"])),
            Ok(Command::Live {
                project: PathBuf::from("examples/first-pulse"),
                route: None,
                backend: BackendKind::Auto,
                sample_rate: None,
                block_frames: None,
                maximum_voices: DEFAULT_MAXIMUM_VOICES,
                poll_ms: DEFAULT_POLL_MILLISECONDS,
                policy: ReloadPolicy::NextBar(None),
            })
        );
    }

    #[test]
    fn live_accepts_an_explicit_clock_cycle_and_geometry() {
        assert_eq!(
            parse_command(&arguments(&[
                "live",
                "--backend",
                "pipewire",
                "--sample-rate",
                "44100",
                "--block-size",
                "128",
                "--voices",
                "32",
                "--poll-ms",
                "50",
                "--apply",
                "cycle:five",
                "--route",
                "full",
                "examples/first-pulse",
            ])),
            Ok(Command::Live {
                project: PathBuf::from("examples/first-pulse"),
                route: Some("full".to_owned()),
                backend: BackendKind::PipeWire,
                sample_rate: Some(44_100),
                block_frames: Some(128),
                maximum_voices: 32,
                poll_ms: 50,
                policy: ReloadPolicy::NextCycle(
                    ClockId::parse("clock:five").expect("valid clock id")
                ),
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
                route: None,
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
    fn render_defaults_are_explicit_and_device_free() {
        assert_eq!(
            parse_command(&arguments(&["render", "examples/first-pulse"])),
            Ok(Command::Render {
                project: PathBuf::from("examples/first-pulse"),
                route: None,
                output: None,
                encoding: WavEncoding::Float32,
                sample_rate: DEFAULT_SAMPLE_RATE,
                block_frames: DEFAULT_BLOCK_FRAMES,
                maximum_voices: DEFAULT_MAXIMUM_VOICES,
                tail_frames: 0,
                overwrite: false,
            })
        );
    }

    #[test]
    fn render_accepts_format_geometry_tail_and_force() {
        assert_eq!(
            parse_command(&arguments(&[
                "render",
                "--output",
                "mix.wav",
                "--format",
                "pcm16",
                "--sample-rate",
                "96000",
                "--block-size",
                "512",
                "--voices",
                "128",
                "--tail-frames",
                "96000",
                "--route",
                "sparse",
                "--force",
                "examples/first-pulse",
            ])),
            Ok(Command::Render {
                project: PathBuf::from("examples/first-pulse"),
                route: Some("sparse".to_owned()),
                output: Some(PathBuf::from("mix.wav")),
                encoding: WavEncoding::Pcm16,
                sample_rate: 96_000,
                block_frames: 512,
                maximum_voices: 128,
                tail_frames: 96_000,
                overwrite: true,
            })
        );
    }

    #[test]
    fn render_rejects_invalid_format_and_geometry() {
        assert!(parse_command(&arguments(&["render", "--format", "mp3"])).is_err());
        assert!(parse_command(&arguments(&["render", "--sample-rate", "0"])).is_err());
        assert!(parse_command(&arguments(&["render", "--block-size", "0"])).is_err());
        assert!(parse_command(&arguments(&["render", "--voices", "0"])).is_err());
        assert!(parse_command(&arguments(&["render", "--tail-frames", "-1"])).is_err());
    }

    #[test]
    fn normative_project_has_the_documented_sample_schedule() {
        let project_root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/first-pulse");
        let project = mcore_project::load_project(project_root).expect("example must load");
        let snapshot = prepare_loaded_project(
            &project,
            mcore_scheduler::SampleRate::new(48_000).expect("valid sample rate"),
            DEFAULT_BLOCK_FRAMES,
            None,
        )
        .expect("example must schedule");

        assert_eq!(snapshot.notes().len(), 35);
        assert_eq!(snapshot.first_frame(), Some(0));
        assert_eq!(snapshot.end_frame(), Some(302_000));
        assert_eq!(snapshot.notes()[0].start_frame(), 0);
        assert_eq!(snapshot.notes()[0].end_frame(), 12_000);
        assert!(snapshot.notes()[0].sample_asset_index().is_some());
        assert_eq!(snapshot.assets().assets()[0].frames().len(), 6_000);
        assert!((snapshot.notes()[0].frequency_hz() - 440.0).abs() < 1e-9);
    }

    #[test]
    fn nonlinear_reference_project_resolves_two_deterministic_routes() {
        let project_root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/nonlinear-pulse");
        let project = mcore_project::load_project(project_root).expect("example must load");
        let rate = mcore_scheduler::SampleRate::new(48_000).expect("valid sample rate");
        let full = prepare_loaded_project(&project, rate, DEFAULT_BLOCK_FRAMES, Some("full"))
            .expect("full route");
        let sparse = prepare_loaded_project(&project, rate, DEFAULT_BLOCK_FRAMES, Some("sparse"))
            .expect("sparse route");

        let full_arrangement = full.arrangement().expect("prepared graph");
        let sparse_arrangement = sparse.arrangement().expect("prepared graph");
        assert_eq!(full_arrangement.route(), "full");
        assert_eq!(full_arrangement.visits().len(), 4);
        assert_eq!(full.notes().len(), 14);
        assert_eq!(full.end_frame(), Some(192_000));
        assert_eq!(sparse_arrangement.route(), "sparse");
        assert_eq!(sparse_arrangement.visits().len(), 3);
        assert_eq!(sparse.notes().len(), 8);
        assert_eq!(sparse.end_frame(), Some(144_000));
        assert_ne!(full.notes(), sparse.notes());
        assert!(
            prepare_loaded_project(&project, rate, DEFAULT_BLOCK_FRAMES, Some("missing")).is_err()
        );
    }

    #[test]
    fn unknown_command_is_not_silently_accepted() {
        assert!(parse_command(&arguments(&["bounce"])).is_err());
    }
}
