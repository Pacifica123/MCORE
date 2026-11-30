//! Prepared plugin graph and isolated process bridge for MCORE.
//!
//! The main audio engine never loads third-party dynamic libraries. A CLAP
//! binary is opened by `mcore-plugin-host` in a child process. The realtime
//! side exchanges preallocated stereo blocks through bounded SPSC queues and
//! falls back to a one-block-delayed dry signal if the process is missing,
//! late, or dead.

#![forbid(unsafe_code)]

use rtrb::{Consumer, PopError, Producer, PushError, RingBuffer};
use std::env;
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const PLUGIN_MANIFEST_FILE: &str = "plugins.mcore";
const MAX_PLUGIN_MANIFEST_BYTES: u64 = 1024 * 1024;
const QUEUE_CAPACITY: usize = 3;
const OFFLINE_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const PROTOCOL_MAGIC: [u8; 4] = *b"MCPG";
const PROTOCOL_VERSION: u8 = 1;
const KIND_PROCESS: u8 = 1;
const KIND_RESET: u8 = 2;
const KIND_STOP: u8 = 3;
const STATUS_OK: u32 = 0;
const STATUS_FAILED: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PluginFormat {
    Clap,
    Lv2,
    Vst3,
}

impl PluginFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clap => "clap",
            Self::Lv2 => "lv2",
            Self::Vst3 => "vst3",
        }
    }
}

impl fmt::Display for PluginFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for PluginFormat {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "clap" => Ok(Self::Clap),
            "lv2" => Ok(Self::Lv2),
            "vst3" => Ok(Self::Vst3),
            other => Err(format!(
                "unknown plugin format {other:?}; expected clap, lv2, or vst3"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NotePrecision {
    ClapNoteExpressions,
    Midi2,
    Midi1,
    None,
}

impl NotePrecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClapNoteExpressions => "clap-note-expressions",
            Self::Midi2 => "midi2",
            Self::Midi1 => "midi1",
            Self::None => "none",
        }
    }

    pub const fn loses_microtonal_precision(self) -> bool {
        matches!(self, Self::Midi1 | Self::None)
    }

    pub const fn loses_sample_timing(self) -> bool {
        matches!(self, Self::Midi1 | Self::None)
    }
}

impl fmt::Display for NotePrecision {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for NotePrecision {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "clap-note-expressions" | "native" => Ok(Self::ClapNoteExpressions),
            "midi2" => Ok(Self::Midi2),
            "midi1" => Ok(Self::Midi1),
            "none" => Ok(Self::None),
            other => Err(format!(
                "unknown note precision {other:?}; expected clap-note-expressions, midi2, midi1, or none"
            )),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PluginDeclaration {
    name: String,
    format: PluginFormat,
    path: PathBuf,
    plugin_id: String,
    note_precision: NotePrecision,
}

impl PluginDeclaration {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn format(&self) -> PluginFormat {
        self.format
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    pub const fn note_precision(&self) -> NotePrecision {
        self.note_precision
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PluginManifest {
    declarations: Vec<PluginDeclaration>,
}

impl PluginManifest {
    pub fn declarations(&self) -> &[PluginDeclaration] {
        &self.declarations
    }

    pub fn parse(source: &str) -> Result<Self, PluginManifestError> {
        let mut declarations = Vec::new();
        for (line_index, line) in source.lines().enumerate() {
            let line_number = line_index + 1;
            let content = strip_comment(line).trim();
            if content.is_empty() {
                continue;
            }
            let tokens = tokenize(content).map_err(|message| PluginManifestError::Syntax {
                line: line_number,
                message,
            })?;
            if tokens.len() < 5 || tokens[0] != "plugin" {
                return Err(PluginManifestError::Syntax {
                    line: line_number,
                    message: "expected: plugin NAME FORMAT \"PATH\" \"PLUGIN_ID\" [precision=MODE]"
                        .to_owned(),
                });
            }
            let name = tokens[1].clone();
            validate_name(&name).map_err(|message| PluginManifestError::Syntax {
                line: line_number,
                message,
            })?;
            if declarations
                .iter()
                .any(|declaration: &PluginDeclaration| declaration.name == name)
            {
                return Err(PluginManifestError::DuplicateName {
                    line: line_number,
                    name,
                });
            }
            let format = tokens[2]
                .parse()
                .map_err(|message| PluginManifestError::Syntax {
                    line: line_number,
                    message,
                })?;
            let path = validate_relative_path(Path::new(&tokens[3])).map_err(|message| {
                PluginManifestError::Syntax {
                    line: line_number,
                    message,
                }
            })?;
            let plugin_id = tokens[4].clone();
            if plugin_id.trim().is_empty() {
                return Err(PluginManifestError::Syntax {
                    line: line_number,
                    message: "plugin id must not be empty".to_owned(),
                });
            }
            let mut note_precision = default_precision(format);
            for option in &tokens[5..] {
                let Some(raw) = option.strip_prefix("precision=") else {
                    return Err(PluginManifestError::Syntax {
                        line: line_number,
                        message: format!("unknown plugin option {option:?}"),
                    });
                };
                note_precision = raw.parse().map_err(|message| PluginManifestError::Syntax {
                    line: line_number,
                    message,
                })?;
            }
            declarations.push(PluginDeclaration {
                name,
                format,
                path,
                plugin_id,
                note_precision,
            });
        }
        Ok(Self { declarations })
    }
}

fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character == '#' && !quoted {
            return &line[..index];
        }
    }
    line
}

fn tokenize(line: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for character in line.chars() {
        if escaped {
            let decoded = match character {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '"' => '"',
                '\\' => '\\',
                other => return Err(format!("unsupported escape sequence \\{other}")),
            };
            current.push(decoded);
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character.is_whitespace() && !quoted {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(character);
        }
    }
    if escaped || quoted {
        return Err("unterminated quoted string".to_owned());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

fn validate_name(name: &str) -> Result<(), String> {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return Err("plugin name must not be empty".to_owned());
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return Err(format!("invalid plugin name {name:?}"));
    }
    if characters.any(|character| !(character.is_ascii_alphanumeric() || character == '_')) {
        return Err(format!("invalid plugin name {name:?}"));
    }
    Ok(())
}

fn validate_relative_path(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err("plugin path must be a non-empty project-relative path".to_owned());
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(format!(
                "plugin path {} must not contain '.', '..', roots, or prefixes",
                path.display()
            ));
        }
    }
    Ok(path.to_path_buf())
}

const fn default_precision(format: PluginFormat) -> NotePrecision {
    match format {
        PluginFormat::Clap => NotePrecision::ClapNoteExpressions,
        PluginFormat::Lv2 => NotePrecision::Midi1,
        PluginFormat::Vst3 => NotePrecision::Midi2,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PluginManifestError {
    Io { path: PathBuf, message: String },
    Syntax { line: usize, message: String },
    DuplicateName { line: usize, name: String },
}

impl fmt::Display for PluginManifestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, message } => {
                write!(formatter, "cannot read {}: {message}", path.display())
            }
            Self::Syntax { line, message } => {
                write!(
                    formatter,
                    "invalid {PLUGIN_MANIFEST_FILE}:{line}: {message}"
                )
            }
            Self::DuplicateName { line, name } => write!(
                formatter,
                "invalid {PLUGIN_MANIFEST_FILE}:{line}: duplicate plugin name {name:?}"
            ),
        }
    }
}

impl Error for PluginManifestError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedPluginNode {
    name: String,
    format: PluginFormat,
    library_path: PathBuf,
    plugin_id: String,
    note_precision: NotePrecision,
    present_at_prepare: bool,
}

impl PreparedPluginNode {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub const fn format(&self) -> PluginFormat {
        self.format
    }

    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    pub const fn note_precision(&self) -> NotePrecision {
        self.note_precision
    }

    pub const fn present_at_prepare(&self) -> bool {
        self.present_at_prepare
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PreparedPluginGraph {
    nodes: Vec<PreparedPluginNode>,
}

impl PreparedPluginGraph {
    pub const fn empty() -> Self {
        Self { nodes: Vec::new() }
    }

    /// Transient desktop audition bypass: omit named nodes from the prepared chain.
    pub fn without_names(mut self, disabled: &std::collections::BTreeSet<String>) -> Self {
        self.nodes.retain(|node| !disabled.contains(node.name()));
        self
    }
    pub fn nodes(&self) -> &[PreparedPluginNode] {
        &self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn precision_notices(&self) -> impl Iterator<Item = PrecisionNotice<'_>> {
        self.nodes.iter().filter_map(|node| {
            let loses_microtonal_precision = node.note_precision.loses_microtonal_precision();
            let loses_sample_timing = node.note_precision.loses_sample_timing();
            if loses_microtonal_precision || loses_sample_timing {
                Some(PrecisionNotice {
                    plugin_name: &node.name,
                    note_precision: node.note_precision,
                    loses_microtonal_precision,
                    loses_sample_timing,
                })
            } else {
                None
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PrecisionNotice<'a> {
    pub plugin_name: &'a str,
    pub note_precision: NotePrecision,
    pub loses_microtonal_precision: bool,
    pub loses_sample_timing: bool,
}

pub fn load_and_prepare(project_root: &Path) -> Result<PreparedPluginGraph, PluginManifestError> {
    let manifest_path = project_root.join(PLUGIN_MANIFEST_FILE);
    let metadata = match fs::metadata(&manifest_path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(PreparedPluginGraph::empty());
        }
        Err(error) => {
            return Err(PluginManifestError::Io {
                path: manifest_path,
                message: error.to_string(),
            });
        }
    };
    if !metadata.is_file() {
        return Err(PluginManifestError::Io {
            path: manifest_path,
            message: "plugin manifest is not a regular file".to_owned(),
        });
    }
    if metadata.len() > MAX_PLUGIN_MANIFEST_BYTES {
        return Err(PluginManifestError::Io {
            path: manifest_path,
            message: format!(
                "plugin manifest is {} bytes; limit is {MAX_PLUGIN_MANIFEST_BYTES}",
                metadata.len()
            ),
        });
    }
    let source = match fs::read_to_string(&manifest_path) {
        Ok(source) => source,
        Err(error) => {
            return Err(PluginManifestError::Io {
                path: manifest_path,
                message: error.to_string(),
            });
        }
    };
    prepare_source(project_root, &source)
}

/// Prepare the validated editor-side manifest without writing it to disk.
pub fn prepare_source(
    project_root: &Path,
    source: &str,
) -> Result<PreparedPluginGraph, PluginManifestError> {
    let manifest = PluginManifest::parse(source)?;
    let canonical_root =
        fs::canonicalize(project_root).map_err(|error| PluginManifestError::Io {
            path: project_root.to_path_buf(),
            message: format!("cannot resolve project root: {error}"),
        })?;
    let mut nodes = Vec::with_capacity(manifest.declarations.len());
    for declaration in manifest.declarations {
        let candidate = project_root.join(&declaration.path);
        let (library_path, present_at_prepare) = if candidate.is_file() {
            let canonical =
                fs::canonicalize(&candidate).map_err(|error| PluginManifestError::Io {
                    path: candidate.clone(),
                    message: format!("cannot resolve plugin binary: {error}"),
                })?;
            if !canonical.starts_with(&canonical_root) {
                return Err(PluginManifestError::Io {
                    path: candidate,
                    message: "plugin binary resolves outside the project folder".to_owned(),
                });
            }
            (canonical, true)
        } else {
            (candidate, false)
        };
        nodes.push(PreparedPluginNode {
            name: declaration.name,
            format: declaration.format,
            library_path,
            plugin_id: declaration.plugin_id,
            note_precision: declaration.note_precision,
            present_at_prepare,
        });
    }
    Ok(PreparedPluginGraph { nodes })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PluginBlockReport {
    pub nodes: usize,
    pub processed_nodes: u64,
    pub bypassed_nodes: u64,
    pub failed_nodes: u64,
}

pub struct PluginGraphRuntime {
    nodes: Vec<NodeRuntime>,
    block_frames: usize,
}

impl PluginGraphRuntime {
    pub fn new(
        graph: &PreparedPluginGraph,
        sample_rate: u32,
        block_frames: usize,
    ) -> Result<Self, PluginRuntimeConfigError> {
        Self::new_with_mode(
            graph,
            sample_rate,
            block_frames,
            PluginExecutionMode::Realtime,
        )
    }

    pub fn new_offline(
        graph: &PreparedPluginGraph,
        sample_rate: u32,
        block_frames: usize,
    ) -> Result<Self, PluginRuntimeConfigError> {
        Self::new_with_mode(
            graph,
            sample_rate,
            block_frames,
            PluginExecutionMode::Offline,
        )
    }

    fn new_with_mode(
        graph: &PreparedPluginGraph,
        sample_rate: u32,
        block_frames: usize,
        mode: PluginExecutionMode,
    ) -> Result<Self, PluginRuntimeConfigError> {
        if sample_rate == 0 {
            return Err(PluginRuntimeConfigError::ZeroSampleRate);
        }
        if block_frames == 0 {
            return Err(PluginRuntimeConfigError::ZeroBlockSize);
        }
        let nodes = graph
            .nodes
            .iter()
            .map(|node| NodeRuntime::new(node.clone(), sample_rate, block_frames, mode))
            .collect();
        Ok(Self {
            nodes,
            block_frames,
        })
    }

    pub fn process_stereo(&mut self, left: &mut [f32], right: &mut [f32]) -> PluginBlockReport {
        let frames = left.len().min(right.len());
        let mut report = PluginBlockReport {
            nodes: self.nodes.len(),
            ..PluginBlockReport::default()
        };
        for offset in (0..frames).step_by(self.block_frames) {
            let end = offset.saturating_add(self.block_frames).min(frames);
            for node in &mut self.nodes {
                let node_report = node.process(&mut left[offset..end], &mut right[offset..end]);
                report.processed_nodes += node_report.processed as u64;
                report.bypassed_nodes += node_report.bypassed as u64;
                report.failed_nodes += node_report.failed as u64;
            }
        }
        report
    }

    pub fn reset(&mut self) {
        for node in &mut self.nodes {
            node.reset();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PluginExecutionMode {
    Realtime,
    Offline,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PluginRuntimeConfigError {
    ZeroSampleRate,
    ZeroBlockSize,
}

impl fmt::Display for PluginRuntimeConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroSampleRate => write!(formatter, "plugin sample rate must be positive"),
            Self::ZeroBlockSize => write!(formatter, "plugin block size must be positive"),
        }
    }
}

impl Error for PluginRuntimeConfigError {}

#[derive(Clone, Copy, Debug, Default)]
struct NodeBlockReport {
    processed: bool,
    bypassed: bool,
    failed: bool,
}

struct NodeRuntime {
    request: Option<Producer<AudioBlock>>,
    response: Option<Consumer<AudioBlock>>,
    offline: bool,
    pool: Vec<AudioBlock>,
    input_left: Vec<f32>,
    input_right: Vec<f32>,
    fallback_left: Vec<f32>,
    fallback_right: Vec<f32>,
    generation: u64,
    sequence: u64,
    stop: Arc<AtomicBool>,
    _worker: Option<JoinHandle<()>>,
    static_failure: bool,
}

impl NodeRuntime {
    fn new(
        node: PreparedPluginNode,
        sample_rate: u32,
        block_frames: usize,
        mode: PluginExecutionMode,
    ) -> Self {
        let mut pool = Vec::with_capacity(QUEUE_CAPACITY);
        for _ in 0..QUEUE_CAPACITY {
            pool.push(AudioBlock::new(block_frames));
        }
        let input_left = vec![0.0; block_frames];
        let input_right = vec![0.0; block_frames];
        let fallback_left = vec![0.0; block_frames];
        let fallback_right = vec![0.0; block_frames];
        let stop = Arc::new(AtomicBool::new(false));

        if node.format != PluginFormat::Clap || !node.present_at_prepare {
            return Self {
                request: None,
                response: None,
                offline: mode == PluginExecutionMode::Offline,
                pool,
                input_left,
                input_right,
                fallback_left,
                fallback_right,
                generation: 1,
                sequence: 0,
                stop,
                _worker: None,
                static_failure: true,
            };
        }

        let (request_producer, request_consumer) = RingBuffer::new(QUEUE_CAPACITY);
        let (response_producer, response_consumer) = RingBuffer::new(QUEUE_CAPACITY);
        let worker_stop = Arc::clone(&stop);
        let worker = thread::Builder::new()
            .name(format!("mcore-plugin-{}", node.name))
            .spawn(move || {
                run_node_worker(
                    node,
                    sample_rate,
                    block_frames,
                    request_consumer,
                    response_producer,
                    worker_stop,
                );
            })
            .ok();
        let static_failure = worker.is_none();
        Self {
            request: worker.as_ref().map(|_| request_producer),
            response: worker.as_ref().map(|_| response_consumer),
            offline: mode == PluginExecutionMode::Offline,
            pool,
            input_left,
            input_right,
            fallback_left,
            fallback_right,
            generation: 1,
            sequence: 0,
            stop,
            _worker: worker,
            static_failure,
        }
    }

    fn process(&mut self, left: &mut [f32], right: &mut [f32]) -> NodeBlockReport {
        if self.offline {
            return self.process_offline(left, right);
        }

        self.process_realtime(left, right)
    }

    fn process_realtime(&mut self, left: &mut [f32], right: &mut [f32]) -> NodeBlockReport {
        let frames = left.len().min(right.len()).min(self.input_left.len());
        self.input_left[..frames].copy_from_slice(&left[..frames]);
        self.input_right[..frames].copy_from_slice(&right[..frames]);

        let expected_sequence = self.sequence.checked_sub(1);
        let mut selected: Option<AudioBlock> = None;
        let mut saw_failure = self.static_failure;
        if let Some(response) = &mut self.response {
            loop {
                match response.pop() {
                    Ok(block) => {
                        if block.generation == self.generation
                            && Some(block.sequence) == expected_sequence
                        {
                            saw_failure |= !block.success;
                            selected = Some(block);
                        } else {
                            self.pool.push(block);
                        }
                    }
                    Err(PopError::Empty) => break,
                }
            }
        }

        let processed = selected.as_ref().is_some_and(|block| block.success);
        if let Some(block) = selected.as_ref().filter(|block| block.success) {
            left[..frames].copy_from_slice(&block.left[..frames]);
            right[..frames].copy_from_slice(&block.right[..frames]);
        } else {
            left[..frames].copy_from_slice(&self.fallback_left[..frames]);
            right[..frames].copy_from_slice(&self.fallback_right[..frames]);
        }
        self.fallback_left[..frames].copy_from_slice(&self.input_left[..frames]);
        self.fallback_right[..frames].copy_from_slice(&self.input_right[..frames]);
        if frames < left.len() {
            left[frames..].fill(0.0);
        }
        if frames < right.len() {
            right[frames..].fill(0.0);
        }

        if let Some(block) = selected {
            self.pool.push(block);
        }
        let mut queued = false;
        if let Some(request) = &mut self.request {
            if let Some(mut block) = self.pool.pop() {
                block.generation = self.generation;
                block.sequence = self.sequence;
                block.frames = frames;
                block.success = false;
                block.left[..frames].copy_from_slice(&self.input_left[..frames]);
                block.right[..frames].copy_from_slice(&self.input_right[..frames]);
                match request.push(block) {
                    Ok(()) => queued = true,
                    Err(PushError::Full(block)) => self.pool.push(block),
                }
            }
        }
        self.sequence = self.sequence.wrapping_add(1);

        NodeBlockReport {
            processed,
            bypassed: !processed,
            failed: saw_failure || !queued,
        }
    }

    fn process_offline(&mut self, left: &mut [f32], right: &mut [f32]) -> NodeBlockReport {
        if self.static_failure {
            return NodeBlockReport {
                processed: false,
                bypassed: true,
                failed: true,
            };
        }

        let frames = left.len().min(right.len()).min(self.input_left.len());
        let Some(mut block) = self.pool.pop() else {
            self.disable();
            return NodeBlockReport {
                processed: false,
                bypassed: true,
                failed: true,
            };
        };
        block.generation = self.generation;
        block.sequence = self.sequence;
        block.frames = frames;
        block.success = false;
        block.left[..frames].copy_from_slice(&left[..frames]);
        block.right[..frames].copy_from_slice(&right[..frames]);

        let queued = if let Some(request) = &mut self.request {
            match request.push(block) {
                Ok(()) => true,
                Err(PushError::Full(returned)) => {
                    self.pool.push(returned);
                    false
                }
            }
        } else {
            self.pool.push(block);
            false
        };
        if !queued {
            self.disable();
            return NodeBlockReport {
                processed: false,
                bypassed: true,
                failed: true,
            };
        }

        let deadline = Instant::now() + OFFLINE_RESPONSE_TIMEOUT;
        let mut selected = None;
        while Instant::now() < deadline {
            let response = self
                .response
                .as_mut()
                .and_then(|response| match response.pop() {
                    Ok(block) => Some(block),
                    Err(PopError::Empty) => None,
                });
            if let Some(block) = response {
                if block.generation == self.generation && block.sequence == self.sequence {
                    selected = Some(block);
                    break;
                }
                self.pool.push(block);
            } else {
                thread::sleep(Duration::from_micros(100));
            }
        }

        self.sequence = self.sequence.wrapping_add(1);
        let Some(block) = selected else {
            self.disable();
            return NodeBlockReport {
                processed: false,
                bypassed: true,
                failed: true,
            };
        };
        let processed = block.success;
        if processed {
            left[..frames].copy_from_slice(&block.left[..frames]);
            right[..frames].copy_from_slice(&block.right[..frames]);
        }
        self.pool.push(block);
        if !processed {
            self.disable();
        }
        NodeBlockReport {
            processed,
            bypassed: !processed,
            failed: !processed,
        }
    }

    fn disable(&mut self) {
        self.static_failure = true;
        self.stop.store(true, Ordering::Release);
        self.request = None;
        self.response = None;
    }

    fn reset(&mut self) {
        self.generation = self.generation.wrapping_add(1).max(1);
        self.sequence = 0;
        self.input_left.fill(0.0);
        self.input_right.fill(0.0);
        self.fallback_left.fill(0.0);
        self.fallback_right.fill(0.0);
        if let Some(response) = &mut self.response {
            while let Ok(block) = response.pop() {
                self.pool.push(block);
            }
        }
    }
}

impl Drop for NodeRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

struct AudioBlock {
    generation: u64,
    sequence: u64,
    frames: usize,
    success: bool,
    left: Box<[f32]>,
    right: Box<[f32]>,
}

impl AudioBlock {
    fn new(block_frames: usize) -> Self {
        Self {
            generation: 0,
            sequence: 0,
            frames: 0,
            success: false,
            left: vec![0.0; block_frames].into_boxed_slice(),
            right: vec![0.0; block_frames].into_boxed_slice(),
        }
    }
}

fn run_node_worker(
    node: PreparedPluginNode,
    sample_rate: u32,
    block_frames: usize,
    mut requests: Consumer<AudioBlock>,
    mut responses: Producer<AudioBlock>,
    stop: Arc<AtomicBool>,
) {
    let mut host = HostProcess::spawn(&node, sample_rate, block_frames).ok();
    let mut active_generation = 0u64;
    while !stop.load(Ordering::Acquire) {
        let mut block = match requests.pop() {
            Ok(block) => block,
            Err(PopError::Empty) => {
                thread::sleep(Duration::from_micros(100));
                continue;
            }
        };
        block.success = false;
        if let Some(process) = host.as_mut() {
            if block.generation != active_generation {
                if process.reset(block.generation).is_ok() {
                    active_generation = block.generation;
                } else {
                    host = None;
                }
            }
        }
        if let Some(process) = host.as_mut() {
            match process.process(&mut block) {
                Ok(()) => block.success = true,
                Err(_) => host = None,
            }
        }
        loop {
            match responses.push(block) {
                Ok(()) => break,
                Err(PushError::Full(returned)) => {
                    block = returned;
                    if stop.load(Ordering::Acquire) {
                        return;
                    }
                    thread::sleep(Duration::from_micros(100));
                }
            }
        }
    }
    if let Some(mut process) = host {
        let _ = process.stop();
    }
}

struct HostProcess {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl HostProcess {
    fn spawn(node: &PreparedPluginNode, sample_rate: u32, block_frames: usize) -> io::Result<Self> {
        let executable = host_executable()?;
        let mut child = Command::new(executable)
            .arg("serve")
            .arg("--format")
            .arg(node.format.as_str())
            .arg("--plugin")
            .arg(&node.library_path)
            .arg("--id")
            .arg(&node.plugin_id)
            .arg("--sample-rate")
            .arg(sample_rate.to_string())
            .arg("--block-size")
            .arg(block_frames.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("plugin host stdin is unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("plugin host stdout is unavailable"))?;
        let mut output = BufReader::new(stdout);
        let mut ready = String::new();
        output.read_line(&mut ready)?;
        if ready.trim_end() != "READY" {
            let _ = child.kill();
            return Err(io::Error::other(format!(
                "plugin host rejected node: {}",
                ready.trim_end()
            )));
        }
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn reset(&mut self, generation: u64) -> io::Result<()> {
        write_header(
            &mut self.input,
            WireHeader {
                kind: KIND_RESET,
                generation,
                sequence: 0,
                frames: 0,
                status: STATUS_OK,
            },
        )?;
        self.input.flush()?;
        let response = read_header(&mut self.output)?;
        if response.kind != KIND_RESET
            || response.generation != generation
            || response.status != STATUS_OK
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid plugin reset response",
            ));
        }
        Ok(())
    }

    fn process(&mut self, block: &mut AudioBlock) -> io::Result<()> {
        write_header(
            &mut self.input,
            WireHeader {
                kind: KIND_PROCESS,
                generation: block.generation,
                sequence: block.sequence,
                frames: u32::try_from(block.frames)
                    .map_err(|_| io::Error::other("plugin block is too large"))?,
                status: STATUS_OK,
            },
        )?;
        write_samples(&mut self.input, &block.left[..block.frames])?;
        write_samples(&mut self.input, &block.right[..block.frames])?;
        self.input.flush()?;

        let response = read_header(&mut self.output)?;
        if response.kind != KIND_PROCESS
            || response.generation != block.generation
            || response.sequence != block.sequence
            || usize::try_from(response.frames).ok() != Some(block.frames)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid plugin process response",
            ));
        }
        read_samples(&mut self.output, &mut block.left[..block.frames])?;
        read_samples(&mut self.output, &mut block.right[..block.frames])?;
        if response.status != STATUS_OK {
            return Err(io::Error::other("plugin reported processing failure"));
        }
        Ok(())
    }

    fn stop(&mut self) -> io::Result<()> {
        write_header(
            &mut self.input,
            WireHeader {
                kind: KIND_STOP,
                generation: 0,
                sequence: 0,
                frames: 0,
                status: STATUS_OK,
            },
        )?;
        self.input.flush()?;
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for HostProcess {
    fn drop(&mut self) {
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
}

fn host_executable() -> io::Result<OsString> {
    if let Some(path) = env::var_os("MCORE_PLUGIN_HOST") {
        return Ok(path);
    }
    let current = env::current_exe()?;
    let file_name = if cfg!(windows) {
        "mcore-plugin-host.exe"
    } else {
        "mcore-plugin-host"
    };
    Ok(current.with_file_name(file_name).into_os_string())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WireHeader {
    pub kind: u8,
    pub generation: u64,
    pub sequence: u64,
    pub frames: u32,
    pub status: u32,
}

pub fn read_wire_header(reader: &mut impl Read) -> io::Result<WireHeader> {
    read_header(reader)
}

pub fn write_wire_header(writer: &mut impl Write, header: WireHeader) -> io::Result<()> {
    write_header(writer, header)
}

pub fn read_wire_samples(reader: &mut impl Read, samples: &mut [f32]) -> io::Result<()> {
    read_samples(reader, samples)
}

pub fn write_wire_samples(writer: &mut impl Write, samples: &[f32]) -> io::Result<()> {
    write_samples(writer, samples)
}

pub const fn wire_kind_process() -> u8 {
    KIND_PROCESS
}

pub const fn wire_kind_reset() -> u8 {
    KIND_RESET
}

pub const fn wire_kind_stop() -> u8 {
    KIND_STOP
}

pub const fn wire_status_ok() -> u32 {
    STATUS_OK
}

pub const fn wire_status_failed() -> u32 {
    STATUS_FAILED
}

fn write_header(writer: &mut impl Write, header: WireHeader) -> io::Result<()> {
    writer.write_all(&PROTOCOL_MAGIC)?;
    writer.write_all(&[PROTOCOL_VERSION, header.kind])?;
    writer.write_all(&0u16.to_le_bytes())?;
    writer.write_all(&header.generation.to_le_bytes())?;
    writer.write_all(&header.sequence.to_le_bytes())?;
    writer.write_all(&header.frames.to_le_bytes())?;
    writer.write_all(&header.status.to_le_bytes())
}

fn read_header(reader: &mut impl Read) -> io::Result<WireHeader> {
    let mut magic = [0u8; 4];
    reader.read_exact(&mut magic)?;
    if magic != PROTOCOL_MAGIC {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid plugin protocol magic",
        ));
    }
    let mut byte = [0u8; 1];
    reader.read_exact(&mut byte)?;
    if byte[0] != PROTOCOL_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported plugin protocol version",
        ));
    }
    reader.read_exact(&mut byte)?;
    let kind = byte[0];
    let mut reserved = [0u8; 2];
    reader.read_exact(&mut reserved)?;
    if reserved != [0, 0] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid plugin protocol reserved field",
        ));
    }
    let generation = read_u64(reader)?;
    let sequence = read_u64(reader)?;
    let frames = read_u32(reader)?;
    let status = read_u32(reader)?;
    Ok(WireHeader {
        kind,
        generation,
        sequence,
        frames,
        status,
    })
}

fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0u8; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_u64(reader: &mut impl Read) -> io::Result<u64> {
    let mut bytes = [0u8; 8];
    reader.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn write_samples(writer: &mut impl Write, samples: &[f32]) -> io::Result<()> {
    for sample in samples {
        writer.write_all(&sample.to_le_bytes())?;
    }
    Ok(())
}

fn read_samples(reader: &mut impl Read, samples: &mut [f32]) -> io::Result<()> {
    let mut bytes = [0u8; 4];
    for sample in samples {
        reader.read_exact(&mut bytes)?;
        *sample = f32::from_le_bytes(bytes);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        NotePrecision, PluginFormat, PluginGraphRuntime, PluginManifest, PluginManifestError,
        PreparedPluginGraph,
    };

    #[test]
    fn parses_linear_plugin_chain_and_precision() {
        let manifest = PluginManifest::parse(
            r#"
# post-master chain
plugin prism clap "plugins/prism.clap" "org.example.prism"
plugin legacy lv2 "plugins/legacy.so" "urn:example:legacy" precision=midi1
"#,
        )
        .expect("manifest");
        assert_eq!(manifest.declarations().len(), 2);
        assert_eq!(manifest.declarations()[0].format(), PluginFormat::Clap);
        assert_eq!(
            manifest.declarations()[1].note_precision(),
            NotePrecision::Midi1
        );
    }

    #[test]
    fn rejects_parent_directory_escape() {
        let error = PluginManifest::parse(r#"plugin bad clap "../bad.clap" "org.example.bad""#)
            .expect_err("escape must fail");
        assert!(matches!(error, PluginManifestError::Syntax { .. }));
    }

    #[test]
    fn empty_graph_is_bit_transparent() {
        let graph = PreparedPluginGraph::empty();
        let mut runtime = PluginGraphRuntime::new(&graph, 48_000, 4).expect("runtime");
        let mut left = [1.0, 2.0, 3.0, 4.0];
        let mut right = [-1.0, -2.0, -3.0, -4.0];
        let report = runtime.process_stereo(&mut left, &mut right);
        assert_eq!(left, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(right, [-1.0, -2.0, -3.0, -4.0]);
        assert_eq!(report.nodes, 0);
    }

    #[test]
    fn missing_plugin_uses_delayed_dry_bypass_without_failing_runtime() {
        let manifest = PluginManifest::parse(
            r#"plugin absent clap "plugins/absent.clap" "org.example.absent""#,
        )
        .expect("manifest");
        let declaration = &manifest.declarations()[0];
        let graph = PreparedPluginGraph {
            nodes: vec![super::PreparedPluginNode {
                name: declaration.name().to_owned(),
                format: declaration.format(),
                library_path: "plugins/absent.clap".into(),
                plugin_id: declaration.plugin_id().to_owned(),
                note_precision: declaration.note_precision(),
                present_at_prepare: false,
            }],
        };
        let mut runtime = PluginGraphRuntime::new(&graph, 48_000, 4).expect("runtime");
        let mut first_left = [1.0, 2.0, 3.0, 4.0];
        let mut first_right = [-1.0, -2.0, -3.0, -4.0];
        let first = runtime.process_stereo(&mut first_left, &mut first_right);
        assert_eq!(first_left, [0.0; 4]);
        assert_eq!(first_right, [0.0; 4]);
        assert_eq!(first.failed_nodes, 1);

        let mut second_left = [5.0, 6.0, 7.0, 8.0];
        let mut second_right = [-5.0, -6.0, -7.0, -8.0];
        let second = runtime.process_stereo(&mut second_left, &mut second_right);
        assert_eq!(second_left, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(second_right, [-1.0, -2.0, -3.0, -4.0]);
        assert_eq!(second.bypassed_nodes, 1);
        assert_eq!(second.failed_nodes, 1);
    }
}
