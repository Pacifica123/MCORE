use mcore_domain::{EXPERIMENTAL_FORMAT_VERSION, ProjectId, ProjectMetadata};
use mcore_language::{Diagnostic, TextSpan};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

const REQUIRED_KEYS: [&str; 6] = [
    "format",
    "format_version",
    "project_id",
    "title",
    "entry",
    "deterministic_seed",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectManifest {
    format_version: u32,
    project_id: ProjectId,
    title: String,
    entry: PathBuf,
    deterministic_seed: u64,
}

impl ProjectManifest {
    pub const fn format_version(&self) -> u32 {
        self.format_version
    }

    pub const fn project_id(&self) -> &ProjectId {
        &self.project_id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn entry(&self) -> &Path {
        &self.entry
    }

    pub const fn deterministic_seed(&self) -> u64 {
        self.deterministic_seed
    }

    pub fn metadata(&self) -> ProjectMetadata {
        ProjectMetadata::new(
            self.project_id.clone(),
            self.title.clone(),
            self.deterministic_seed,
        )
    }
}

#[derive(Clone, Debug)]
struct ManifestValue {
    raw: String,
    span: TextSpan,
}

pub fn parse_manifest(
    path: impl Into<String>,
    source: &str,
) -> Result<ProjectManifest, Vec<Diagnostic>> {
    let path = path.into();
    let mut values = HashMap::new();
    let mut diagnostics = Vec::new();
    let mut line_offset = 0;

    for line_with_newline in source.split_inclusive('\n') {
        let line = line_with_newline
            .strip_suffix('\n')
            .unwrap_or(line_with_newline);
        parse_line(
            &path,
            source,
            line,
            line_offset,
            &mut values,
            &mut diagnostics,
        );
        line_offset += line_with_newline.len();
    }
    if source.is_empty() {
        line_offset = 0;
    }

    for key in REQUIRED_KEYS {
        if !values.contains_key(key) {
            diagnostics.push(Diagnostic::error(
                &path,
                source,
                TextSpan::empty(line_offset.min(source.len())),
                "MCP102",
                format!("manifest is missing required field {key:?}"),
            ));
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let format = parse_string_field(&path, source, &values, "format", &mut diagnostics);
    if let Some((format, span)) = format {
        if format != "mcore-project" {
            diagnostics.push(Diagnostic::error(
                &path,
                source,
                span,
                "MCP103",
                format!("unsupported project format {format:?}"),
            ));
        }
    }
    let format_version =
        parse_u32_field(&path, source, &values, "format_version", &mut diagnostics);
    if let Some((version, span)) = format_version {
        if version != EXPERIMENTAL_FORMAT_VERSION {
            diagnostics.push(Diagnostic::error(
                &path,
                source,
                span,
                "MCP103",
                format!(
                    "unsupported format_version {version}; this build reads experimental v{EXPERIMENTAL_FORMAT_VERSION}"
                ),
            ));
        }
    }
    let project_id = parse_string_field(&path, source, &values, "project_id", &mut diagnostics)
        .and_then(|(value, span)| match ProjectId::parse(value) {
            Ok(id) => Some(id),
            Err(error) => {
                diagnostics.push(Diagnostic::error(
                    &path,
                    source,
                    span,
                    "MCP104",
                    format!("invalid project_id: {error}"),
                ));
                None
            }
        });
    let title = parse_string_field(&path, source, &values, "title", &mut diagnostics).and_then(
        |(value, span)| {
            if value.trim().is_empty() {
                diagnostics.push(Diagnostic::error(
                    &path,
                    source,
                    span,
                    "MCP104",
                    "project title must not be empty",
                ));
                None
            } else {
                Some(value)
            }
        },
    );
    let entry = parse_string_field(&path, source, &values, "entry", &mut diagnostics)
        .and_then(|(value, span)| validate_entry(&path, source, value, span, &mut diagnostics));
    let deterministic_seed = parse_u64_field(
        &path,
        source,
        &values,
        "deterministic_seed",
        &mut diagnostics,
    )
    .map(|(value, _)| value);

    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    Ok(ProjectManifest {
        format_version: format_version.expect("validated required field").0,
        project_id: project_id.expect("validated required field"),
        title: title.expect("validated required field"),
        entry: entry.expect("validated required field"),
        deterministic_seed: deterministic_seed.expect("validated required field"),
    })
}

fn parse_line(
    path: &str,
    source: &str,
    line: &str,
    line_offset: usize,
    values: &mut HashMap<String, ManifestValue>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let content_end = comment_start(line).unwrap_or(line.len());
    let content = &line[..content_end];
    let trimmed_start = content.len() - content.trim_start().len();
    let trimmed_end = content.trim_end().len();
    if trimmed_start >= trimmed_end {
        return;
    }
    let content = &content[trimmed_start..trimmed_end];
    let Some(equals_relative) = content.find('=') else {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            TextSpan::new(
                line_offset + trimmed_start,
                line_offset + trimmed_start + content.len(),
            ),
            "MCP100",
            "expected 'key = value' in project manifest",
        ));
        return;
    };
    let key_part = &content[..equals_relative];
    let value_part = &content[equals_relative + 1..];
    let key = key_part.trim();
    let value = value_part.trim();
    let key_start = line_offset + trimmed_start + (key_part.len() - key_part.trim_start().len());
    let value_start = line_offset
        + trimmed_start
        + equals_relative
        + 1
        + (value_part.len() - value_part.trim_start().len());
    let key_span = TextSpan::new(key_start, key_start + key.len());
    let value_span = TextSpan::new(value_start, value_start + value.len());

    if !is_manifest_key(key) {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            key_span,
            "MCP101",
            format!("unknown manifest field {key:?}"),
        ));
        return;
    }
    if value.is_empty() {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            TextSpan::empty(value_start),
            "MCP100",
            format!("manifest field {key:?} has no value"),
        ));
        return;
    }
    if values.contains_key(key) {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            key_span,
            "MCP101",
            format!("duplicate manifest field {key:?}"),
        ));
        return;
    }
    values.insert(
        key.to_owned(),
        ManifestValue {
            raw: value.to_owned(),
            span: value_span,
        },
    );
}

fn comment_start(line: &str) -> Option<usize> {
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character == '#' && !quoted {
            return Some(index);
        }
    }
    None
}

fn is_manifest_key(key: &str) -> bool {
    REQUIRED_KEYS.contains(&key)
}

fn parse_string_field(
    path: &str,
    source: &str,
    values: &HashMap<String, ManifestValue>,
    key: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(String, TextSpan)> {
    let value = values.get(key)?;
    match parse_basic_string(&value.raw) {
        Ok(parsed) => Some((parsed, value.span)),
        Err(message) => {
            diagnostics.push(Diagnostic::error(
                path, source, value.span, "MCP105", message,
            ));
            None
        }
    }
}

fn parse_u32_field(
    path: &str,
    source: &str,
    values: &HashMap<String, ManifestValue>,
    key: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(u32, TextSpan)> {
    parse_integer_field(path, source, values, key, diagnostics, |raw| raw.parse())
}

fn parse_u64_field(
    path: &str,
    source: &str,
    values: &HashMap<String, ManifestValue>,
    key: &str,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<(u64, TextSpan)> {
    parse_integer_field(path, source, values, key, diagnostics, |raw| raw.parse())
}

fn parse_integer_field<T>(
    path: &str,
    source: &str,
    values: &HashMap<String, ManifestValue>,
    key: &str,
    diagnostics: &mut Vec<Diagnostic>,
    parse: impl FnOnce(&str) -> Result<T, std::num::ParseIntError>,
) -> Option<(T, TextSpan)> {
    let value = values.get(key)?;
    match parse(&value.raw) {
        Ok(parsed) => Some((parsed, value.span)),
        Err(_) => {
            diagnostics.push(Diagnostic::error(
                path,
                source,
                value.span,
                "MCP105",
                format!("manifest field {key:?} must be a non-negative integer"),
            ));
            None
        }
    }
}

fn parse_basic_string(raw: &str) -> Result<String, String> {
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return Err("manifest string must use double quotes".to_owned());
    }
    let body = &raw[1..raw.len() - 1];
    let mut result = String::new();
    let mut characters = body.chars();
    while let Some(character) = characters.next() {
        if character == '"' {
            return Err("unescaped double quote inside manifest string".to_owned());
        }
        if character != '\\' {
            result.push(character);
            continue;
        }
        let escaped = characters
            .next()
            .ok_or_else(|| "manifest string ends with an incomplete escape".to_owned())?;
        match escaped {
            '"' => result.push('"'),
            '\\' => result.push('\\'),
            'n' => result.push('\n'),
            't' => result.push('\t'),
            other => return Err(format!("unsupported manifest string escape \\{other}")),
        }
    }
    Ok(result)
}

fn validate_entry(
    path: &str,
    source: &str,
    value: String,
    span: TextSpan,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<PathBuf> {
    if value.is_empty() || value.contains('\\') {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            span,
            "MCP106",
            "entry must be a non-empty relative POSIX path",
        ));
        return None;
    }
    let entry = PathBuf::from(&value);
    if entry
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            span,
            "MCP106",
            "entry must stay inside the project and cannot contain '.', '..', or a root",
        ));
        return None;
    }
    if entry.extension().and_then(|extension| extension.to_str()) != Some("mcore") {
        diagnostics.push(Diagnostic::error(
            path,
            source,
            span,
            "MCP106",
            "entry must point to a .mcore file",
        ));
        return None;
    }
    Some(entry)
}

#[cfg(test)]
mod tests {
    use super::parse_manifest;

    const VALID: &str = r#"format = "mcore-project"
format_version = 0
project_id = "project:test"
title = "Test"
entry = "score/main.mcore"
deterministic_seed = 42
"#;

    #[test]
    fn strict_manifest_parses_known_fields() {
        let manifest = parse_manifest("mcore.toml", VALID).expect("valid manifest");
        assert_eq!(manifest.project_id().as_str(), "project:test");
        assert_eq!(manifest.entry().to_str(), Some("score/main.mcore"));
        assert_eq!(manifest.deterministic_seed(), 42);
    }

    #[test]
    fn parent_path_is_rejected() {
        let source = VALID.replace("score/main.mcore", "../outside.mcore");
        let diagnostics = parse_manifest("mcore.toml", &source).expect_err("must fail");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "MCP106")
        );
    }

    #[test]
    fn unknown_field_is_not_silently_ignored() {
        let source = format!("{VALID}magic = true\n");
        let diagnostics = parse_manifest("mcore.toml", &source).expect_err("must fail");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "MCP101")
        );
    }

    #[test]
    fn malformed_quoted_string_is_rejected() {
        let source = VALID.replace("\"Test\"", "\"Te\"st\"");
        let diagnostics = parse_manifest("mcore.toml", &source).expect_err("must fail");
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "MCP105")
        );
    }
}
