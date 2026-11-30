//! Declarative assertions over native offline audio, not over a second synthesizer.
use super::{
    Arc, Command, Diagnostic, ExitCode, PathBuf, SampleRate, load_project, prepare_loaded_project,
};
use mcore_render::{AudioAnalysis, analyze_snapshot};
use std::fs;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Options {
    assertions: bool,
    tail_frames: u64,
    range_ms: Option<(u64, u64)>,
}

pub(super) fn parse(arguments: &[String]) -> Result<Command, String> {
    let mut options = Options::default();
    let mut probe = Vec::new();
    let mut i = 0;
    while i < arguments.len() {
        match arguments[i].as_str() {
            "--json" => i += 1,
            "--assert" => {
                options.assertions = true;
                i += 1;
            }
            "--tail-frames" => {
                options.tail_frames = arguments
                    .get(i + 1)
                    .ok_or("missing --tail-frames value")?
                    .parse()
                    .map_err(|_| "invalid --tail-frames")?;
                i += 2;
            }
            "--range" => {
                let (a, b) = arguments
                    .get(i + 1)
                    .and_then(|v| v.split_once(".."))
                    .ok_or("--range requires STARTs..ENDs")?;
                fn millis(s: &str) -> Result<u64, String> {
                    let raw = s.strip_suffix('s').ok_or("range time requires s suffix")?;
                    let (whole, fraction) = raw.split_once('.').unwrap_or((raw, ""));
                    if whole.is_empty()
                        || !whole.bytes().all(|b| b.is_ascii_digit())
                        || fraction.len() > 3
                        || !fraction.bytes().all(|b| b.is_ascii_digit())
                    {
                        return Err("range time needs seconds with up to 3 decimals".into());
                    }
                    let n = whole.parse::<u64>().map_err(|_| "invalid range seconds")?;
                    if n > 600 {
                        return Err("range time exceeds 600 seconds".into());
                    }
                    let f = if fraction.is_empty() {
                        0
                    } else {
                        fraction
                            .parse::<u64>()
                            .map_err(|_| "invalid milliseconds")?
                            * 10u64.pow(3 - fraction.len() as u32)
                    };
                    Ok(n * 1000 + f)
                }
                let start = millis(a)?;
                let end = millis(b)?;
                if start >= end || end > 600_000 {
                    return Err("range must be increasing within 600 seconds".into());
                }
                options.range_ms = Some((start, end));
                i += 2;
            }
            "--route" | "--sample-rate" | "--block-size" | "--voices" => {
                probe.push(arguments[i].clone());
                probe.push(
                    arguments
                        .get(i + 1)
                        .ok_or("missing analysis option value")?
                        .clone(),
                );
                i += 2;
            }
            _ => {
                probe.push(arguments[i].clone());
                i += 1;
            }
        }
    }
    match super::parse_probe(&probe)? {
        Command::Probe {
            project,
            route,
            sample_rate,
            block_frames,
            maximum_voices,
        } => Ok(Command::Analyze {
            project,
            route,
            sample_rate,
            block_frames,
            maximum_voices,
            options,
        }),
        _ => Err("invalid analysis arguments".into()),
    }
}

struct Assertion {
    line: usize,
    metric: String,
    op: String,
    expected: f64,
}
impl Assertion {
    fn evaluate(&self, actual: Option<f64>) -> bool {
        actual.is_some_and(|v| match self.op.as_str() {
            "<=" => v <= self.expected,
            ">=" => v >= self.expected,
            "<" => v < self.expected,
            ">" => v > self.expected,
            "==" => v == self.expected,
            "!=" => v != self.expected,
            _ => false,
        })
    }
}
fn parse_assertions(text: &str) -> Result<Vec<Assertion>, String> {
    let mut result = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let fields: Vec<_> = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if fields.is_empty() {
            continue;
        }
        let ["assert", metric, op, value] = fields.as_slice() else {
            return Err(format!(
                "assertions.mcore:{}: expected assert METRIC OP NUMBER",
                i + 1
            ));
        };
        if !AudioAnalysis::METRICS.contains(metric)
            || !["<=", ">=", "<", ">", "==", "!="].contains(op)
        {
            return Err(format!(
                "assertions.mcore:{}: unknown metric or comparison",
                i + 1
            ));
        }
        let expected = value
            .parse::<f64>()
            .map_err(|_| format!("assertions.mcore:{}: invalid number", i + 1))?;
        if !expected.is_finite() || result.len() >= 64 {
            return Err(format!(
                "assertions.mcore:{}: nonfinite threshold or more than 64 assertions",
                i + 1
            ));
        }
        result.push(Assertion {
            line: i + 1,
            metric: (*metric).to_owned(),
            op: (*op).to_owned(),
            expected,
        });
    }
    if result.is_empty() {
        return Err("assertions.mcore has no assertions".into());
    }
    Ok(result)
}
fn read_assertions(root: &std::path::Path) -> Result<Vec<Assertion>, String> {
    let path = root.join("assertions.mcore");
    let metadata = fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 65536 {
        return Err("assertions.mcore must be a regular non-symlink file <=64 KiB".into());
    }
    parse_assertions(&fs::read_to_string(path).map_err(|e| e.to_string())?)
}
fn number(v: Option<f64>) -> String {
    v.filter(|n| n.is_finite())
        .map_or_else(|| "null".into(), |n| n.to_string())
}
fn failure(diagnostics: Vec<Diagnostic>) -> ExitCode {
    let items = diagnostics
        .iter()
        .map(Diagnostic::to_json)
        .collect::<Vec<_>>()
        .join(",");
    println!(
        r#"{{"schema_version":1,"ok":false,"diagnostics":[{items}],"metrics":null,"assertions":[]}}"#
    );
    ExitCode::FAILURE
}
fn error(path: &std::path::Path, message: impl Into<String>) -> ExitCode {
    failure(vec![Diagnostic::file_error(
        path.display().to_string(),
        "MCA001",
        message,
    )])
}

pub(super) fn run(
    path: PathBuf,
    route: Option<String>,
    rate: u32,
    block: usize,
    voices: usize,
    options: Options,
) -> ExitCode {
    if !(8000..=192000).contains(&rate)
        || !(1..=16384).contains(&block)
        || !(1..=256).contains(&voices)
    {
        return error(&path, "analysis geometry outside limits");
    }
    let project = match load_project(&path) {
        Ok(p) => p,
        Err(d) => return failure(d),
    };
    let assertions = if options.assertions {
        match read_assertions(project.root()) {
            Ok(a) => a,
            Err(e) => return error(&path, e),
        }
    } else {
        Vec::new()
    };
    let sample_rate = match SampleRate::new(rate) {
        Ok(r) => r,
        Err(e) => return error(&path, e.to_string()),
    };
    let snapshot = match prepare_loaded_project(&project, sample_rate, block, route.as_deref()) {
        Ok(s) => s,
        Err(e) => return error(&path, e),
    };
    let range = options.range_ms.map(|(a, b)| {
        (
            (a * u64::from(rate) + 500) / 1000,
            (b * u64::from(rate) + 500) / 1000,
        )
    });
    let report = match analyze_snapshot(Arc::new(snapshot), voices, options.tail_frames, range) {
        Ok(r) => r,
        Err(e) => return error(&path, e),
    };
    let metrics = AudioAnalysis::METRICS
        .iter()
        .map(|name| format!("\"{name}\":{}", number(report.metric(name))))
        .collect::<Vec<_>>()
        .join(",");
    let mut ok = report.nonfinite_samples == 0;
    let results = assertions
        .iter()
        .map(|a| {
            let actual = report.metric(&a.metric);
            let pass = a.evaluate(actual);
            ok &= pass;
            format!(
                r#"{{"line":{},"metric":"{}","op":"{}","expected":{},"actual":{},"pass":{}}}"#,
                a.line,
                a.metric,
                a.op,
                a.expected,
                number(actual),
                pass
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    println!(
        r#"{{"schema_version":1,"ok":{ok},"sample_rate":{},"channels":{},"from_frame":{},"to_frame":{},"metrics":{{{metrics}}},"assertions":[{results}],"diagnostics":[]}}"#,
        report.sample_rate, report.channels, report.from_frame, report.to_frame
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assertion_contract() {
        let a = parse_assertions("assert peak <= 0.95\nassert overload_samples == 0").unwrap();
        assert!(a[0].evaluate(Some(0.9)));
        assert!(!a[0].evaluate(None));
        assert!(!a[0].evaluate(Some(1.)));
        for bad in [
            "assert x == 0",
            "assert peak ~= 1",
            "assert peak <= NaN",
            "",
        ] {
            assert!(parse_assertions(bad).is_err());
        }
    }
    #[test]
    fn options_contract() {
        let args = [
            "examples/language-motion",
            "--range",
            "1.5s..2s",
            "--assert",
            "--json",
        ]
        .map(str::to_owned);
        let Command::Analyze { options, .. } = parse(&args).unwrap() else {
            panic!("wrong command")
        };
        assert_eq!(options.range_ms, Some((1500, 2000)));
        assert!(options.assertions);
    }
}
