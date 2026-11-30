//! Header imports are resolved by the file-owning project layer, not the DSL parser.
use crate::{MAX_SCORE_BYTES, read_utf8, validate_entry_is_inside_root};
use mcore_language::{Diagnostic, DiagnosticSeverity, TextSpan};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_MODULES: usize = 64;
const MAX_DEPTH: usize = 16;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceSegment {
    pub path: String,
    pub original: String,
    pub start: usize,
}

impl SourceSegment {
    pub fn local_span(&self, span: TextSpan) -> Option<TextSpan> {
        let end = self.start + self.original.len();
        (span.start >= self.start && span.end <= end && span.start <= span.end)
            .then(|| TextSpan::new(span.start - self.start, span.end - self.start))
    }
}

pub(crate) struct ExpandedScore {
    pub text: String,
    pub modular: bool,
    pub segments: Vec<SourceSegment>,
}

impl ExpandedScore {
    pub fn remap(&self, diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
        if !self.modular {
            return diagnostics;
        }
        diagnostics
            .into_iter()
            .map(|d| {
                let byte = d.range.start.byte;
                let Some(segment) = self.segments.iter().rev().find(|s| s.start <= byte) else {
                    return d;
                };
                let start = (byte - segment.start).min(segment.original.len());
                let end = d
                    .range
                    .end
                    .byte
                    .saturating_sub(segment.start)
                    .min(segment.original.len())
                    .max(start);
                // Imports are blanked with equal byte lengths, so normal token offsets are exact.
                if !segment.original.is_char_boundary(start)
                    || !segment.original.is_char_boundary(end)
                {
                    return d;
                }
                match d.severity {
                    DiagnosticSeverity::Error => Diagnostic::error(
                        &segment.path,
                        &segment.original,
                        TextSpan::new(start, end),
                        d.code,
                        d.message,
                    ),
                    DiagnosticSeverity::Warning => Diagnostic::warning(
                        &segment.path,
                        &segment.original,
                        TextSpan::new(start, end),
                        d.code,
                        d.message,
                    ),
                }
            })
            .collect()
    }
}

struct Resolver<'a> {
    root: &'a Path,
    overlay: &'a BTreeMap<PathBuf, String>,
    visiting: HashSet<String>,
    loaded: HashSet<String>,
    output: ExpandedScore,
    input_bytes: usize,
}

fn problem(path: &str, message: impl Into<String>) -> Vec<Diagnostic> {
    vec![Diagnostic::file_error(path, "MCP201", message)]
}

#[cfg(test)]
pub(crate) fn expand(
    root: &Path,
    entry: &Path,
    source: String,
) -> Result<ExpandedScore, Vec<Diagnostic>> {
    expand_overlay(root, entry, source, &BTreeMap::new())
}

pub(crate) fn expand_overlay(
    root: &Path,
    entry: &Path,
    source: String,
    overlay: &BTreeMap<PathBuf, String>,
) -> Result<ExpandedScore, Vec<Diagnostic>> {
    let entry_key = fs::canonicalize(entry)
        .map_err(|e| problem(&entry.display().to_string(), e.to_string()))?;
    let mut resolver = Resolver {
        root,
        overlay,
        visiting: HashSet::new(),
        loaded: HashSet::new(),
        output: ExpandedScore {
            text: String::new(),
            modular: false,
            segments: Vec::new(),
        },
        input_bytes: 0,
    };
    resolver.visit(
        entry_key.to_string_lossy().into_owned(),
        entry.display().to_string(),
        source,
        0,
    )?;
    Ok(resolver.output)
}

fn builtin(name: &str) -> Option<&'static str> {
    match name {
        "std.instruments" => Some(include_str!("std/instruments.mcore")),
        "std.rhythm" => Some(include_str!("std/rhythm.mcore")),
        "std.spectral" => Some(include_str!("std/spectral.mcore")),
        _ => None,
    }
}

impl Resolver<'_> {
    fn visit(
        &mut self,
        key: String,
        path: String,
        original: String,
        depth: usize,
    ) -> Result<(), Vec<Diagnostic>> {
        if self.visiting.contains(&key) {
            return Err(problem(&path, "cyclic module import"));
        }
        if self.loaded.contains(&key) {
            return Ok(());
        }
        if depth > MAX_DEPTH || self.loaded.len() + self.visiting.len() >= MAX_MODULES {
            return Err(problem(&path, "module count or depth limit exceeded"));
        }
        self.input_bytes = self
            .input_bytes
            .checked_add(original.len())
            .ok_or_else(|| problem(&path, "module size overflow"))?;
        if self.input_bytes > MAX_SCORE_BYTES as usize {
            return Err(problem(&path, "combined module source exceeds 8 MiB"));
        }
        self.visiting.insert(key.clone());
        let mut masked = String::with_capacity(original.len());
        let mut header = true;
        for line in original.split_inclusive('\n') {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("//") {
                masked.push_str(line);
                continue;
            }
            let directive = trimmed
                .split_once(char::is_whitespace)
                .filter(|(word, _)| *word == "include" || *word == "use");
            if let Some((word, arg)) = directive {
                if !header {
                    return Err(problem(
                        &path,
                        "imports must precede all musical declarations",
                    ));
                }
                self.output.modular = true;
                let arg = arg.trim();
                if word == "use" {
                    let text = builtin(arg).ok_or_else(|| {
                        problem(&path, format!("unknown standard module {arg:?}"))
                    })?;
                    self.visit(arg.to_owned(), arg.to_owned(), text.to_owned(), depth + 1)?;
                } else {
                    let raw = arg
                        .strip_prefix('"')
                        .and_then(|s| s.strip_suffix('"'))
                        .ok_or_else(|| {
                            problem(
                                &path,
                                "include requires a quoted project-relative .mcore path",
                            )
                        })?;
                    let relative = Path::new(raw);
                    if raw.is_empty()
                        || !raw.is_ascii()
                        || raw.contains('\\')
                        || raw
                            .split('/')
                            .any(|part| part.is_empty() || part == "." || part == "..")
                        || relative.extension().and_then(|s| s.to_str()) != Some("mcore")
                        || !relative
                            .components()
                            .all(|c| matches!(c, Component::Normal(_)))
                    {
                        return Err(problem(
                            &path,
                            "include path must contain only normal project-relative components and end in .mcore",
                        ));
                    }
                    let mut target = PathBuf::from(self.root);
                    for component in relative.components() {
                        target.push(component.as_os_str());
                        let meta = fs::symlink_metadata(&target).map_err(|e| {
                            problem(&path, format!("cannot resolve include {raw:?}: {e}"))
                        })?;
                        if meta.file_type().is_symlink() {
                            return Err(problem(&path, "symlink module paths are forbidden"));
                        }
                    }
                    validate_entry_is_inside_root(self.root, &target)?;
                    let canonical =
                        fs::canonicalize(&target).map_err(|e| problem(&path, e.to_string()))?;
                    let id = canonical.to_string_lossy().into_owned();
                    if !self.loaded.contains(&id) {
                        let text = match self.overlay.get(&canonical) {
                            Some(text) => text.clone(),
                            None => read_utf8(&target, MAX_SCORE_BYTES, "score module")?,
                        };
                        self.visit(id, target.display().to_string(), text, depth + 1)?;
                    }
                }
                for b in line.bytes() {
                    masked.push(if b == b'\n' { '\n' } else { ' ' });
                }
            } else {
                header = false;
                masked.push_str(line);
            }
        }
        let start = self.output.text.len();
        self.output.text.push_str(&masked);
        self.output.segments.push(SourceSegment {
            path,
            original,
            start,
        });
        // A separator is needed only between modules; the nonmodular path is byte-identical.
        if depth != 0 && !self.output.text.ends_with('\n') {
            self.output.text.push('\n');
        }
        self.visiting.remove(&key);
        self.loaded.insert(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "mcore-modules-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
        fn write(&self, name: &str, text: &str) {
            fs::write(self.0.join(name), text).unwrap();
        }
        fn expand(&self, text: &str) -> Result<ExpandedScore, Vec<Diagnostic>> {
            self.write("main.mcore", text);
            expand(&self.0, &self.0.join("main.mcore"), text.to_owned())
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dependencies_once_and_original_diagnostics() {
        let f = Fixture::new();
        f.write("cell.mcore", "use std.rhythm\n@\n");
        let expanded = f
            .expand("include \"cell.mcore\"\nuse std.rhythm\n")
            .unwrap();
        assert_eq!(expanded.text.matches("pattern std-cell").count(), 1);
        let parsed = mcore_language::parse("expanded", expanded.text.clone());
        let diagnostics = expanded.remap(parsed.diagnostics);
        assert!(
            diagnostics
                .iter()
                .any(|d| d.range.path.ends_with("cell.mcore") && d.range.start.line == 2)
        );
    }
    #[test]
    fn rejects_cycles_traversal_and_late_imports() {
        let f = Fixture::new();
        f.write("cell.mcore", "include \"main.mcore\"\n");
        for text in [
            "include \"cell.mcore\"\n",
            "include \"../outside.mcore\"\n",
            "const x = 1\nuse std.rhythm\n",
            "use std.nonexistent\n",
        ] {
            assert!(f.expand(text).is_err(), "{text}");
        }
    }
    #[test]
    fn modular_example_loads() {
        let root =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/language-modules");
        let loaded = crate::load_project(root).unwrap();
        assert!(loaded.is_modular());
        assert_eq!(loaded.document().tracks[0].notes().len(), 24);
    }
}
