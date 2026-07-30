use mcore_domain::{EXPERIMENTAL_FORMAT_VERSION, Rational};
use std::env;
use std::process::ExitCode;

const HELP: &str = "\
MCORE — Music Computational Orchestration and Rhythmic Engine

Usage:
  mcore contracts    Show the contracts established by the bootstrap build
  mcore --version    Show the program version
  mcore --help       Show this help

This bootstrap build does not play audio yet.
";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Contracts,
    Help,
    Version,
}

fn parse_command(argument: Option<&str>) -> Result<Command, String> {
    match argument {
        None | Some("--help" | "-h" | "help") => Ok(Command::Help),
        Some("--version" | "-V" | "version") => Ok(Command::Version),
        Some("contracts") => Ok(Command::Contracts),
        Some(other) => Err(format!("unknown command {other:?}")),
    }
}

fn main() -> ExitCode {
    let mut arguments = env::args();
    let _binary = arguments.next();
    let argument = arguments.next();

    if let Some(extra) = arguments.next() {
        eprintln!("unexpected extra argument {extra:?}\n\n{HELP}");
        return ExitCode::from(2);
    }

    match parse_command(argument.as_deref()) {
        Ok(Command::Help) => print!("{HELP}"),
        Ok(Command::Version) => println!("mcore {}", env!("CARGO_PKG_VERSION")),
        Ok(Command::Contracts) => print_contracts(),
        Err(error) => {
            eprintln!("{error}\n\n{HELP}");
            return ExitCode::from(2);
        }
    }

    ExitCode::SUCCESS
}

fn print_contracts() {
    let tuplet = Rational::new(1, 7).expect("constant fraction is valid");
    println!("project format: experimental v{EXPERIMENTAL_FORMAT_VERSION}");
    println!("musical time: exact rational values (example: {tuplet})");
    println!("pitch: tuning degree, ratio/cents offset, or exact hertz");
    println!("editor: external text editor and atomic file reload");
    println!("audio input: intentionally outside the product boundary");
    println!("built-in AI: intentionally absent");
}

#[cfg(test)]
mod tests {
    use super::{Command, parse_command};

    #[test]
    fn no_arguments_opens_help() {
        assert_eq!(parse_command(None), Ok(Command::Help));
    }

    #[test]
    fn contracts_command_is_explicit() {
        assert_eq!(parse_command(Some("contracts")), Ok(Command::Contracts));
    }

    #[test]
    fn unknown_command_is_not_silently_accepted() {
        assert!(parse_command(Some("render")).is_err());
    }
}
