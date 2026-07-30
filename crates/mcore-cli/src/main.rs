use mcore_domain::{EXPERIMENTAL_FORMAT_VERSION, ProjectDocument, Rational};
use mcore_project::{Diagnostic, ProjectWatchEvent, ProjectWatcher, load_project};
use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

const DEFAULT_POLL_MILLISECONDS: u64 = 250;

const HELP: &str = "\
MCORE — Music Computational Orchestration and Rhythmic Engine

Usage:
  mcore check [PROJECT]                 Parse and validate a project folder
  mcore watch [PROJECT] [--poll-ms N]   Watch external-editor changes
  mcore contracts                       Show fixed product contracts
  mcore --version                       Show the program version
  mcore --help                          Show this help

PROJECT defaults to the current directory. This build parses music but does not
play audio yet.
";

#[derive(Clone, Debug, Eq, PartialEq)]
enum Command {
    Check(PathBuf),
    Contracts,
    Help,
    Version,
    Watch { project: PathBuf, poll_ms: u64 },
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
        "watch" => parse_watch(&arguments[1..]),
        other => Err(format!("unknown command {other:?}")),
    }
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
        Command::Watch { project, poll_ms } => return watch_project(project, poll_ms),
    }
    ExitCode::SUCCESS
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
    println!("audio input: intentionally outside the product boundary");
    println!("built-in AI: intentionally absent");
}

#[cfg(test)]
mod tests {
    use super::{Command, DEFAULT_POLL_MILLISECONDS, parse_command};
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
    fn unknown_command_is_not_silently_accepted() {
        assert!(parse_command(&arguments(&["render"])).is_err());
    }
}
