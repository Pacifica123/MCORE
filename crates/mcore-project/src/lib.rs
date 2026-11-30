//! Safe loading of an MCORE project folder.
//!
//! This layer owns file access. `mcore-language` only sees supplied text, and
//! `mcore-domain` remains independent of both files and syntax.

#![forbid(unsafe_code)]

mod manifest;
mod modules;
mod watch;

pub use manifest::{ProjectManifest, parse_manifest};
pub use mcore_language::{Diagnostic, describe_language};
pub use modules::SourceSegment;
pub use watch::{ProjectWatchEvent, ProjectWatcher};

use mcore_domain::ProjectDocument;
use mcore_language::{SyntaxTree, compile, parse};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
const MAX_SCORE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedProject {
    root: PathBuf,
    manifest: ProjectManifest,
    syntax: SyntaxTree,
    document: ProjectDocument,
    modular: bool,
    sources: Vec<SourceSegment>,
}

impl LoadedProject {
    pub const fn is_modular(&self) -> bool {
        self.modular
    }

    pub fn sources(&self) -> &[SourceSegment] {
        &self.sources
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub const fn manifest(&self) -> &ProjectManifest {
        &self.manifest
    }

    pub const fn syntax(&self) -> &SyntaxTree {
        &self.syntax
    }

    pub const fn document(&self) -> &ProjectDocument {
        &self.document
    }
}

pub fn load_project(root: impl AsRef<Path>) -> Result<LoadedProject, Vec<Diagnostic>> {
    load_project_overlay(root, &BTreeMap::new())
}

/// Overlay keys are canonical paths of existing local files. Imports retain disk resolver rules.
pub fn load_project_overlay(
    root: impl AsRef<Path>,
    overlay: &BTreeMap<PathBuf, String>,
) -> Result<LoadedProject, Vec<Diagnostic>> {
    let (root, manifest, entry_path, expanded) = resolve_score(root.as_ref(), overlay)?;
    let parsed = parse(entry_path.display().to_string(), expanded.text.clone());
    if !parsed.diagnostics.is_empty() {
        return Err(expanded.remap(parsed.diagnostics));
    }
    let compiled = compile(&parsed.syntax, manifest.metadata());
    let Some(document) = compiled.document else {
        return Err(expanded.remap(compiled.diagnostics));
    };

    Ok(LoadedProject {
        root,
        manifest,
        syntax: parsed.syntax,
        document,
        modular: expanded.modular,
        sources: expanded.segments,
    })
}

/// Resolve module sources even if the musical body does not parse. Used for IDE navigation.
pub fn resolve_project_sources(
    root: impl AsRef<Path>,
    overlay: &BTreeMap<PathBuf, String>,
) -> Result<Vec<SourceSegment>, Vec<Diagnostic>> {
    resolve_score(root.as_ref(), overlay).map(|(_, _, _, score)| score.segments)
}

fn resolve_score(
    root: &Path,
    overlay: &BTreeMap<PathBuf, String>,
) -> Result<(PathBuf, ProjectManifest, PathBuf, modules::ExpandedScore), Vec<Diagnostic>> {
    let root = root.to_path_buf();
    if !root.is_dir() {
        return Err(vec![Diagnostic::file_error(
            root.display().to_string(),
            "MCP001",
            "project root is not a directory",
        )]);
    }

    let manifest_path = root.join("mcore.toml");
    let manifest_source = read_utf8(&manifest_path, MAX_MANIFEST_BYTES, "project manifest")?;
    let manifest = parse_manifest(manifest_path.display().to_string(), &manifest_source)?;
    let entry_path = root.join(manifest.entry());
    validate_entry_is_inside_root(&root, &entry_path)?;
    let canonical = fs::canonicalize(&entry_path).map_err(|e| {
        vec![Diagnostic::file_error(
            entry_path.display().to_string(),
            "MCP002",
            e.to_string(),
        )]
    })?;
    let score_source = match overlay.get(&canonical) {
        Some(text) => text.clone(),
        None => read_utf8(&entry_path, MAX_SCORE_BYTES, "score entry")?,
    };

    let expanded = modules::expand_overlay(&root, &entry_path, score_source, overlay)?;
    Ok((root, manifest, entry_path, expanded))
}

fn read_utf8(path: &Path, maximum_bytes: u64, label: &str) -> Result<String, Vec<Diagnostic>> {
    let metadata = fs::metadata(path).map_err(|error| {
        vec![Diagnostic::file_error(
            path.display().to_string(),
            "MCP002",
            format!("cannot read {label} metadata: {error}"),
        )]
    })?;
    if !metadata.is_file() {
        return Err(vec![Diagnostic::file_error(
            path.display().to_string(),
            "MCP002",
            format!("{label} is not a regular file"),
        )]);
    }
    if metadata.len() > maximum_bytes {
        return Err(vec![Diagnostic::file_error(
            path.display().to_string(),
            "MCP003",
            format!(
                "{label} is {} bytes; the v0 safety limit is {maximum_bytes} bytes",
                metadata.len()
            ),
        )]);
    }
    fs::read_to_string(path).map_err(|error| {
        vec![Diagnostic::file_error(
            path.display().to_string(),
            "MCP002",
            format!("cannot read {label} as UTF-8: {error}"),
        )]
    })
}

fn validate_entry_is_inside_root(root: &Path, entry: &Path) -> Result<(), Vec<Diagnostic>> {
    let canonical_root = fs::canonicalize(root).map_err(|error| {
        vec![Diagnostic::file_error(
            root.display().to_string(),
            "MCP002",
            format!("cannot resolve project root: {error}"),
        )]
    })?;
    let canonical_entry = fs::canonicalize(entry).map_err(|error| {
        vec![Diagnostic::file_error(
            entry.display().to_string(),
            "MCP002",
            format!("cannot resolve score entry: {error}"),
        )]
    })?;
    if !canonical_entry.starts_with(&canonical_root) {
        return Err(vec![Diagnostic::file_error(
            entry.display().to_string(),
            "MCP004",
            "score entry resolves outside the project folder",
        )]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::load_project;
    use std::path::PathBuf;

    #[test]
    fn normative_example_loads_as_a_project_folder() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/first-pulse");
        let project = load_project(root).expect("normative example must load");

        assert_eq!(
            project.document().metadata.id.as_str(),
            "project:first-pulse"
        );
        assert_eq!(project.document().tracks.len(), 2);
        assert_eq!(project.document().audio_assets.len(), 1);
        assert!(!project.document().tracks[0].notes().is_empty());
        assert_eq!(project.syntax().comments().count(), 3);
    }
}
