//! Multi-file draft ownership. No GUI or audio dependency.
use super::{Application, ApplicationCommand};
use mcore_language::{Diagnostic, TextSpan};
use mcore_project::{
    LoadedProject, SourceSegment, load_project_overlay, parse_manifest, resolve_project_sources,
};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub type SourceBuffers = BTreeMap<PathBuf, String>;
type Result<T> = std::result::Result<T, String>;
const LIMIT: usize = 32 * 1024 * 1024;
const FILE_LIMIT: usize = 8 * 1024 * 1024;
const JOURNAL: &str = ".mcore-desktop-recovery";
static NEXT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct ValidationInput {
    generation: u64,
    revision: u64,
    root: PathBuf,
    buffers: SourceBuffers,
    manifest: String,
}

pub struct ValidationResult {
    generation: u64,
    revision: u64,
    root: PathBuf,
    result: std::result::Result<LoadedProject, Vec<Diagnostic>>,
    sources: Vec<SourceSegment>,
}

impl ValidationInput {
    pub fn run(self) -> ValidationResult {
        let manifest_path = self.root.join("mcore.toml");
        let unsafe_source = self
            .buffers
            .keys()
            .find(|path| safe_file(&self.root, path).is_err());
        let mut result = if let Some(path) = unsafe_source {
            Err(vec![Diagnostic::file_error(
                path.display().to_string(),
                "MCD004",
                "source removed or no longer a safe local regular file",
            )])
        } else if safe_file(&self.root, &manifest_path).is_ok()
            && read(&manifest_path, 256 * 1024).as_ref().ok() == Some(&self.manifest)
        {
            validate(&self.root, &self.buffers)
        } else {
            Err(vec![Diagnostic::file_error(
                manifest_path.display().to_string(),
                "MCD003",
                "manifest changed outside session; reopen",
            )])
        };
        let sources = match &result {
            Ok(project) => project.sources().to_vec(),
            Err(_) => resolve_project_sources(&self.root, &self.buffers).unwrap_or_default(),
        };
        if read(&manifest_path, 256 * 1024).as_ref().ok() != Some(&self.manifest) {
            result = Err(vec![Diagnostic::file_error(
                manifest_path.display().to_string(),
                "MCD003",
                "manifest changed during validation; reopen",
            )]);
        }
        ValidationResult {
            generation: self.generation,
            revision: self.revision,
            root: self.root,
            result,
            sources,
        }
    }
}

pub struct EditingSession {
    generation: u64,
    root: PathBuf,
    entry: PathBuf,
    draft: SourceBuffers,
    saved: SourceBuffers,
    manifest: String,
    revision: u64,
    valid: Option<(u64, LoadedProject)>,
    valid_sidecars: SourceBuffers,
    audio: Option<u64>,
    checked: Option<u64>,
    diagnostics: Vec<Diagnostic>,
    resolved: Vec<SourceSegment>,
    undo: Vec<SourceBuffers>,
    redo: Vec<SourceBuffers>,
    typing_group: Option<(PathBuf, u64)>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn safe_file(root: &Path, path: &Path) -> Result<()> {
    let relative = path.strip_prefix(root).map_err(err)?;
    let mut current = root.to_path_buf();
    for part in relative.components() {
        if !matches!(part, std::path::Component::Normal(_)) {
            return Err("unsafe project path".into());
        }
        current.push(part.as_os_str());
        if fs::symlink_metadata(&current)
            .map_err(err)?
            .file_type()
            .is_symlink()
        {
            return Err(format!("symlink forbidden: {}", current.display()));
        }
    }
    if !fs::metadata(path).map_err(err)?.is_file() {
        return Err("not a regular file".into());
    }
    Ok(())
}

fn read(path: &Path, limit: usize) -> Result<String> {
    let mut text = String::new();
    fs::File::open(path)
        .map_err(err)?
        .take(limit as u64 + 1)
        .read_to_string(&mut text)
        .map_err(err)?;
    if text.len() > limit {
        return Err(format!("file exceeds limit: {}", path.display()));
    }
    Ok(text)
}

fn collect(
    root: &Path,
    dir: &Path,
    files: &mut SourceBuffers,
    size: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > 32 {
        return Err("source inventory depth exceeds 32".into());
    }
    for entry in fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let path = entry.path();
        let kind = entry.file_type().map_err(err)?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with('.')
                && !matches!(name.to_str(), Some("target" | "assets" | "node_modules"))
            {
                collect(root, &path, files, size, depth + 1)?;
            }
        } else if kind.is_file() && path.extension().and_then(|s| s.to_str()) == Some("mcore") {
            safe_file(root, &path)?;
            let text = read(&path, FILE_LIMIT)?;
            *size += text.len();
            if *size > LIMIT || files.len() >= 256 {
                return Err("editor source inventory exceeds 256 files / 32 MiB".into());
            }
            files.insert(path, text);
        }
    }
    Ok(())
}

fn atomic(path: &Path, contents: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or("missing parent")?;
    let temp = parent.join(format!(
        ".mcore-desktop-{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(err)?;
    let outcome = (|| -> std::io::Result<()> {
        file.write_all(contents)?;
        if let Ok(meta) = fs::metadata(path) {
            file.set_permissions(meta.permissions())?;
        }
        file.sync_all()?;
        fs::rename(&temp, path)?;
        fs::File::open(parent)?.sync_all()
    })();
    if outcome.is_err() {
        let _ = fs::remove_file(&temp);
    }
    outcome.map_err(err)
}

fn field(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u64).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn take_field<'a>(data: &mut &'a [u8]) -> Result<&'a str> {
    if data.len() < 8 {
        return Err("truncated recovery journal".into());
    }
    let len =
        usize::try_from(u64::from_le_bytes(data[..8].try_into().map_err(err)?)).map_err(err)?;
    let bytes = *data;
    *data = &bytes[8..];
    if len > data.len() {
        return Err("truncated recovery field".into());
    }
    let (value, tail) = (*data).split_at(len);
    *data = tail;
    std::str::from_utf8(value).map_err(err)
}

fn validate(
    root: &Path,
    buffers: &SourceBuffers,
) -> std::result::Result<LoadedProject, Vec<Diagnostic>> {
    let project = load_project_overlay(root, buffers)?;
    let mut diagnostics = Vec::new();
    for segment in project.sources() {
        let path = Path::new(&segment.path);
        if path.is_absolute() && !buffers.contains_key(path) {
            diagnostics.push(Diagnostic::file_error(
                &segment.path,
                "MCD001",
                "new module on disk: reopen project to import it into the editing session",
            ));
        }
    }
    for name in [
        "plugins.mcore",
        "spatial.mcore",
        "view3d.mcore",
        "assertions.mcore",
    ] {
        let path = root.join(name);
        let Some(text) = buffers.get(&path) else {
            continue;
        };
        let result = match name {
            "plugins.mcore" => mcore_plugin::PluginManifest::parse(text)
                .map(|_| ())
                .map_err(err),
            "spatial.mcore" => mcore_spatial::SpatialScene::parse(text)
                .map(|_| ())
                .map_err(err),
            "view3d.mcore" => mcore_view3d::View3dConfig::parse(text)
                .map(|_| ())
                .map_err(err),
            _ if text.len() <= 65536 => mcore_render::parse_assertions(text).map(|_| ()),
            _ => Err("assertions exceed 64 KiB".into()),
        };
        if let Err(message) = result {
            let line = message
                .split_once(name)
                .and_then(|(_, tail)| tail.strip_prefix(':'))
                .and_then(|tail| tail.split(':').next())
                .and_then(|line| line.parse::<usize>().ok());
            let start = line
                .and_then(|line| {
                    if line <= 1 {
                        Some(0)
                    } else {
                        text.match_indices('\n')
                            .nth(line - 2)
                            .map(|(byte, _)| byte + 1)
                    }
                })
                .unwrap_or(0);
            let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
            diagnostics.push(Diagnostic::error(
                path.display().to_string(),
                text,
                TextSpan::new(start, end),
                "MCD002",
                message,
            ));
        }
    }
    if diagnostics.is_empty() {
        Ok(project)
    } else {
        Err(diagnostics)
    }
}

impl EditingSession {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = fs::canonicalize(root).map_err(err)?;
        let manifest_path = root.join("mcore.toml");
        safe_file(&root, &manifest_path)?;
        let manifest = read(&manifest_path, 256 * 1024)?;
        let parsed =
            parse_manifest(manifest_path.display().to_string(), &manifest).map_err(|ds| {
                ds.iter()
                    .map(Diagnostic::render)
                    .collect::<Vec<_>>()
                    .join("\n")
            })?;
        let entry = root.join(parsed.entry());
        safe_file(&root, &entry)?;
        let mut saved = BTreeMap::new();
        let mut total = 0;
        collect(&root, &root, &mut saved, &mut total, 0)?;
        if !saved.contains_key(&entry) {
            return Err("entry is outside supported editor inventory".into());
        }
        // Include dependencies outside the default inventory if the disk score resolves.
        if let Ok(sources) = resolve_project_sources(&root, &saved) {
            for source in &sources {
                let path = PathBuf::from(&source.path);
                if path.is_absolute() && !saved.contains_key(&path) {
                    safe_file(&root, &path)?;
                    saved.insert(path, source.original.clone());
                }
            }
        }
        Self::check_size(&saved)?;
        let mut session = Self {
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            root,
            entry,
            draft: saved.clone(),
            saved,
            manifest,
            revision: 0,
            valid: None,
            valid_sidecars: BTreeMap::new(),
            audio: None,
            checked: None,
            diagnostics: Vec::new(),
            resolved: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            typing_group: None,
        };
        let result = session.validation_input().run();
        session.accept_validation(result);
        session.restore()?;
        if session.is_dirty() {
            let result = session.validation_input().run();
            session.accept_validation(result);
        }
        Ok(session)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn entry(&self) -> &Path {
        &self.entry
    }
    pub fn buffers(&self) -> &SourceBuffers {
        &self.draft
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn valid(&self) -> Option<(u64, &LoadedProject)> {
        self.valid.as_ref().map(|(rev, p)| (*rev, p))
    }
    pub fn resolved_sources(&self) -> &[SourceSegment] {
        &self.resolved
    }
    pub fn audio_revision(&self) -> Option<u64> {
        self.audio
    }
    /// Called by the owning controller only after observing a rendered block.
    pub fn set_audio_revision(&mut self, revision: Option<u64>) {
        self.audio = revision.filter(|r| *r <= self.revision);
    }
    pub fn valid_sidecars(&self) -> &SourceBuffers {
        &self.valid_sidecars
    }
    fn capture_sidecars(&mut self) {
        self.valid_sidecars = [
            "plugins.mcore",
            "spatial.mcore",
            "view3d.mcore",
            "assertions.mcore",
        ]
        .into_iter()
        .filter_map(|name| {
            let path = self.root.join(name);
            self.draft.get(&path).map(|text| (path, text.clone()))
        })
        .collect();
    }
    pub fn saved_revision(&self) -> Option<u64> {
        (!self.is_dirty()).then_some(self.revision)
    }
    pub fn checked_revision(&self) -> Option<u64> {
        self.checked
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
    pub fn dirty(&self, path: &Path) -> bool {
        self.draft.get(path) != self.saved.get(path)
    }
    pub fn is_dirty(&self) -> bool {
        self.draft != self.saved
    }
    pub fn validation_input(&self) -> ValidationInput {
        ValidationInput {
            generation: self.generation,
            revision: self.revision,
            root: self.root.clone(),
            buffers: self.draft.clone(),
            manifest: self.manifest.clone(),
        }
    }
    pub fn accept_validation(&mut self, result: ValidationResult) -> bool {
        if result.generation != self.generation
            || result.root != self.root
            || result.revision != self.revision
        {
            return false;
        }
        self.checked = Some(result.revision);
        self.resolved = result.sources;
        match result.result {
            Ok(project) => {
                self.valid = Some((result.revision, project));
                self.capture_sidecars();
                self.diagnostics.clear();
            }
            Err(diagnostics) => self.diagnostics = diagnostics,
        }
        true
    }
    fn expect(&self, revision: u64) -> Result<()> {
        if revision != self.revision {
            Err(format!("stale edit: {revision}, current {}", self.revision))
        } else {
            Ok(())
        }
    }
    fn check_size(files: &SourceBuffers) -> Result<()> {
        if files.len() > 256
            || files.values().any(|s| s.len() > FILE_LIMIT)
            || files.values().map(String::len).sum::<usize>() > LIMIT
        {
            return Err("editor source limit exceeded".into());
        }
        Ok(())
    }
    fn push(history: &mut Vec<SourceBuffers>, files: SourceBuffers) {
        history.push(files);
        while history.len() > 64
            || (history.len() > 1
                && history
                    .iter()
                    .flat_map(|f| f.values())
                    .map(String::len)
                    .sum::<usize>()
                    > LIMIT)
        {
            history.remove(0);
        }
    }
    fn commit(&mut self, next: SourceBuffers) -> Result<()> {
        self.commit_group(next, None)
    }
    fn commit_group(&mut self, next: SourceBuffers, group: Option<(PathBuf, u64)>) -> Result<()> {
        if next == self.draft {
            return Ok(());
        }
        Self::check_size(&next)?;
        self.journal(&next)?;
        let previous = std::mem::replace(&mut self.draft, next);
        if group.is_none() || self.typing_group != group || self.undo.is_empty() {
            Self::push(&mut self.undo, previous);
        }
        self.typing_group = group;
        self.redo.clear();
        self.revision += 1;
        Ok(())
    }
    /// One call is one undo transaction; text may be incomplete or invalid.
    pub fn replace(&mut self, revision: u64, changes: SourceBuffers) -> Result<()> {
        self.expect(revision)?;
        let mut next = self.draft.clone();
        for (path, text) in changes {
            let target = next.get_mut(&path).ok_or("unknown or read-only source")?;
            *target = text;
        }
        self.commit(next)
    }
    /// Consecutive keystrokes in one file may share a caller-selected undo group.
    /// A save, history operation or structural transaction terminates the group.
    pub fn type_text(
        &mut self,
        revision: u64,
        path: PathBuf,
        text: String,
        group: u64,
    ) -> Result<()> {
        self.expect(revision)?;
        let mut next = self.draft.clone();
        *next.get_mut(&path).ok_or("unknown or read-only source")? = text;
        self.commit_group(next, Some((path, group)))
    }
    /// Append a DSL declaration to the entry buffer with validation before commit.
    /// Used for new tracks, buses and sends; no parser bypass or flattened document.
    pub fn append_declaration(&mut self, revision: u64, declaration: &str) -> Result<()> {
        self.expect(revision)?;
        if self.valid().map(|v| v.0) != Some(revision) || !self.conflicts().is_empty() {
            return Err("current valid draft and conflict-free sources required".into());
        }
        let mut next = self.draft.clone();
        let entry = next.get_mut(&self.entry).ok_or("entry not in session")?;
        entry.push('\n');
        entry.push_str(declaration);
        entry.push('\n');
        Self::check_size(&next)?;
        let project = validate(&self.root, &next).map_err(|ds| {
            ds.iter()
                .map(Diagnostic::render)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        self.commit(next)?;
        self.resolved = project.sources().to_vec();
        self.valid = Some((self.revision, project));
        self.capture_sidecars();
        self.checked = Some(self.revision);
        self.diagnostics.clear();
        Ok(())
    }
    /// Validated structural edits reuse the existing CST command implementation.
    pub fn structural(&mut self, revision: u64, command: ApplicationCommand) -> Result<()> {
        self.structural_many(revision, vec![command])
    }
    /// Apply a group to a temporary overlay; publish exactly one history transaction on success.
    pub fn structural_many(
        &mut self,
        revision: u64,
        commands: Vec<ApplicationCommand>,
    ) -> Result<()> {
        self.expect(revision)?;
        if !self.conflicts().is_empty() {
            return Err("external changes: reopen before structural edit".into());
        }
        let (valid_revision, loaded) = self.valid.as_ref().ok_or("no valid score")?;
        if *valid_revision != revision {
            return Err("structural edits require current valid draft".into());
        }
        let mut next = self.draft.clone();
        let mut validated = loaded.clone();
        for command in commands {
            if matches!(
                command,
                ApplicationCommand::Undo | ApplicationCommand::Redo | ApplicationCommand::Save
            ) {
                return Err("use session history/save".into());
            }
            validated = Self::apply_structural(&self.root, &mut next, &validated, command)?;
        }
        self.typing_group = None;
        self.commit(next)?;
        self.resolved = validated.sources().to_vec();
        self.valid = Some((self.revision, validated));
        self.capture_sidecars();
        self.checked = Some(self.revision);
        self.diagnostics.clear();
        Ok(())
    }
    fn apply_structural(
        root: &Path,
        next: &mut SourceBuffers,
        loaded: &LoadedProject,
        command: ApplicationCommand,
    ) -> Result<LoadedProject> {
        let mut editor = Application::from_loaded(loaded.clone());
        let before = editor.source.clone();
        editor.execute(0, command).map_err(err)?;
        let after = editor.source;
        if before == after {
            return Ok(loaded.clone());
        }
        let mut start = before
            .bytes()
            .zip(after.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
            start -= 1;
        }
        let mut suffix = before[start..]
            .bytes()
            .rev()
            .zip(after[start..].bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        while !before.is_char_boundary(before.len() - suffix)
            || !after.is_char_boundary(after.len() - suffix)
        {
            suffix -= 1;
        }
        let span = TextSpan::new(start, before.len() - suffix);
        let (segment, local) = loaded
            .sources()
            .iter()
            .rev()
            .find_map(|s| s.local_span(span).map(|local| (s, local)))
            .ok_or("edit crosses module boundary")?;
        let path = PathBuf::from(&segment.path);
        let target = next.get_mut(&path).ok_or("standard library is read-only")?;
        if !target.is_char_boundary(local.start)
            || !target.is_char_boundary(local.end)
            || target[local.start..local.end] != before[span.start..span.end]
        {
            return Err("edit overlaps masked import or invalid span".into());
        }
        target.replace_range(local.start..local.end, &after[start..after.len() - suffix]);
        Self::check_size(next)?;
        let validated = validate(root, next).map_err(|ds| {
            ds.iter()
                .map(Diagnostic::render)
                .collect::<Vec<_>>()
                .join("\n")
        })?;
        Ok(validated)
    }
    pub fn undo(&mut self) -> Result<()> {
        self.typing_group = None;
        if let Some(next) = self.undo.last() {
            self.journal(next)?;
        }
        if let Some(next) = self.undo.pop() {
            Self::push(&mut self.redo, std::mem::replace(&mut self.draft, next));
            self.revision += 1;
        }
        Ok(())
    }
    pub fn redo(&mut self) -> Result<()> {
        self.typing_group = None;
        if let Some(next) = self.redo.last() {
            self.journal(next)?;
        }
        if let Some(next) = self.redo.pop() {
            Self::push(&mut self.undo, std::mem::replace(&mut self.draft, next));
            self.revision += 1;
        }
        Ok(())
    }
    pub fn conflicts(&self) -> Vec<PathBuf> {
        let mut conflicts = Vec::new();
        let manifest = self.root.join("mcore.toml");
        if safe_file(&self.root, &manifest).is_err()
            || read(&manifest, 256 * 1024).as_ref().ok() != Some(&self.manifest)
        {
            conflicts.push(manifest);
        }
        for (path, saved) in &self.saved {
            if safe_file(&self.root, path).is_err()
                || read(path, FILE_LIMIT).as_ref().ok() != Some(saved)
            {
                conflicts.push(path.clone());
            }
        }
        conflicts
    }
    /// Save invalid drafts too. Each file is atomically replaced, not a multi-file ACID commit.
    pub fn save(&mut self, only: Option<&Path>) -> Result<()> {
        self.typing_group = None;
        if let Some(path) = self.conflicts().first() {
            return Err(format!(
                "external change: {} (reopen or reconcile outside editor)",
                path.display()
            ));
        }
        let paths: Vec<_> = self
            .draft
            .keys()
            .filter(|path| only.is_none_or(|p| p == path.as_path()) && self.dirty(path))
            .cloned()
            .collect();
        self.journal(&self.draft)?;
        for path in paths {
            safe_file(&self.root, &path)?;
            if read(&path, FILE_LIMIT)? != self.saved[&path] {
                return Err(format!("external change: {}", path.display()));
            }
            atomic(&path, self.draft[&path].as_bytes())?;
            self.saved.insert(path.clone(), self.draft[&path].clone());
            self.journal(&self.draft)?;
        }
        Ok(())
    }
    /// Explicit conflict resolution: retain the local recovery journal under a unique backup name.
    /// The caller must reopen afterwards; do not continue editing this session.
    pub fn archive_recovery(&self) -> Result<Option<PathBuf>> {
        let source = self.root.join(JOURNAL);
        if !source.exists() {
            return Ok(None);
        }
        safe_file(&self.root, &source)?;
        for _ in 0..128 {
            let backup = self.root.join(format!(
                "{JOURNAL}-{}-{}.bak",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)
            {
                Ok(mut output) => {
                    let mut input = fs::File::open(&source).map_err(err)?;
                    std::io::copy(&mut input, &mut output).map_err(err)?;
                    output.sync_all().map_err(err)?;
                    fs::remove_file(&source).map_err(err)?;
                    return Ok(Some(backup));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(err(e)),
            }
        }
        Err("could not reserve recovery backup".into())
    }
    fn journal(&self, draft: &SourceBuffers) -> Result<()> {
        let path = self.root.join(JOURNAL);
        if path
            .symlink_metadata()
            .is_ok_and(|m| !m.is_file() || m.file_type().is_symlink())
        {
            return Err("unsafe recovery journal".into());
        }
        if draft == &self.saved {
            if path.exists() {
                fs::remove_file(path).map_err(err)?;
            }
            return Ok(());
        }
        let mut data = b"MCORE-D1\n".to_vec();
        field(&mut data, &self.manifest);
        for (file, text) in draft {
            let base = &self.saved[file];
            if base == text {
                continue;
            }
            field(
                &mut data,
                file.strip_prefix(&self.root)
                    .map_err(err)?
                    .to_str()
                    .ok_or("non-UTF8 path")?,
            );
            field(&mut data, base);
            field(&mut data, text);
        }
        atomic(&path, &data)
    }
    fn restore(&mut self) -> Result<()> {
        let path = self.root.join(JOURNAL);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(err(e)),
            Ok(_) => safe_file(&self.root, &path)?,
        }
        let mut data = Vec::new();
        fs::File::open(&path)
            .map_err(err)?
            .take((2 * LIMIT + 1024 * 1024 + 1) as u64)
            .read_to_end(&mut data)
            .map_err(err)?;
        let mut rest = data
            .strip_prefix(b"MCORE-D1\n")
            .ok_or("invalid recovery journal")?;
        if take_field(&mut rest)? != self.manifest.as_str() {
            return Err(
                "manifest changed since recovery journal; manual reconciliation required".into(),
            );
        }
        let mut draft = self.saved.clone();
        while !rest.is_empty() {
            let file = self.root.join(take_field(&mut rest)?);
            let base = take_field(&mut rest)?;
            let text = take_field(&mut rest)?;
            let disk = self.saved.get(&file).ok_or("journal source is missing")?;
            if disk.as_str() != base && disk.as_str() != text {
                return Err(format!(
                    "recovery conflict: {}; journal preserved",
                    file.display()
                ));
            }
            draft.insert(file, text.to_owned());
        }
        Self::check_size(&draft)?;
        if draft != self.saved {
            Self::push(&mut self.undo, self.saved.clone());
            self.draft = draft;
            self.revision = 1;
        }
        self.journal(&self.draft)
    }
}
