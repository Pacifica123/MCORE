use crate::{LoadedProject, load_project};
use mcore_language::Diagnostic;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_WATCHED_FILES: usize = 4_096;
const MAX_HASHED_FILE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectWatchEvent {
    Unchanged,
    Reloaded,
    Rejected { diagnostics: Vec<Diagnostic> },
}

#[derive(Clone, Debug)]
pub struct ProjectWatcher {
    root: PathBuf,
    observed_fingerprint: u64,
    last_good: LoadedProject,
}

impl ProjectWatcher {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, Vec<Diagnostic>> {
        let root = root.as_ref().to_path_buf();
        let last_good = load_project(&root)?;
        let observed_fingerprint = project_fingerprint(&root);
        Ok(Self {
            root,
            observed_fingerprint,
            last_good,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub const fn last_good(&self) -> &LoadedProject {
        &self.last_good
    }

    pub fn poll(&mut self) -> ProjectWatchEvent {
        let fingerprint = project_fingerprint(&self.root);
        if fingerprint == self.observed_fingerprint {
            return ProjectWatchEvent::Unchanged;
        }
        self.observed_fingerprint = fingerprint;

        match load_project(&self.root) {
            Ok(project) => {
                self.last_good = project;
                ProjectWatchEvent::Reloaded
            }
            Err(diagnostics) => ProjectWatchEvent::Rejected { diagnostics },
        }
    }
}

fn project_fingerprint(root: &Path) -> u64 {
    let mut paths = Vec::new();
    collect_watched_paths(root, root, 0, &mut paths);
    paths.sort();
    paths.truncate(MAX_WATCHED_FILES);

    let mut hash = Fnv1a::new();
    for path in paths {
        if let Ok(relative) = path.strip_prefix(root) {
            hash.write(relative.to_string_lossy().as_bytes());
        }
        match fs::metadata(&path) {
            Ok(metadata) if metadata.len() <= MAX_HASHED_FILE_BYTES => match fs::read(&path) {
                Ok(bytes) => hash.write(&bytes),
                Err(error) => hash.write(error.to_string().as_bytes()),
            },
            Ok(metadata) => {
                hash.write(b"oversized");
                hash.write(&metadata.len().to_le_bytes());
            }
            Err(error) => hash.write(error.to_string().as_bytes()),
        }
    }
    hash.finish()
}

fn collect_watched_paths(root: &Path, directory: &Path, depth: usize, paths: &mut Vec<PathBuf>) {
    if depth > 16 || paths.len() >= MAX_WATCHED_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        if paths.len() >= MAX_WATCHED_FILES {
            return;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = entry.file_name();
            if name == ".git" || name == "target" {
                continue;
            }
            collect_watched_paths(root, &path, depth + 1, paths);
        } else if file_type.is_file()
            && (path == root.join("mcore.toml")
                || path.extension().and_then(|extension| extension.to_str()) == Some("mcore")
                || path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("wav")))
        {
            paths.push(path);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET: u64 = 0xcbf29ce484222325;
    const PRIME: u64 = 0x100000001b3;

    const fn new() -> Self {
        Self(Self::OFFSET)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    const fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{ProjectWatchEvent, ProjectWatcher};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

    struct TempProject {
        root: PathBuf,
    }

    impl TempProject {
        fn new() -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "mcore-project-watch-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(root.join("score")).expect("create fixture");
            fs::write(
                root.join("mcore.toml"),
                r#"format = "mcore-project"
format_version = 0
project_id = "project:watch-test"
title = "Watch Test"
entry = "score/main.mcore"
deterministic_seed = 42
"#,
            )
            .expect("write manifest");
            fs::write(root.join("score/main.mcore"), score(1)).expect("write score");
            Self { root }
        }

        fn root(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn score(repeat: u32) -> String {
        format!(
            r#"tuning edo12 = edo(12, period: 2/1, reference: 440 Hz)
clock main = tempo(120 bpm) * meter(4/4)
instrument sine = builtin.sine()
track lead(clock: main, tuning: edo12, instrument: sine) -> master {{
    play note(0, duration: 1/4).repeat({repeat})
}}
"#
        )
    }

    #[test]
    fn rejected_edit_keeps_previous_valid_document() {
        let fixture = TempProject::new();
        let mut watcher = ProjectWatcher::new(fixture.root()).expect("initial project is valid");
        assert_eq!(watcher.last_good().document().tracks[0].notes().len(), 1);

        fs::write(fixture.root().join("score/main.mcore"), "track broken {")
            .expect("write broken edit");
        assert!(matches!(watcher.poll(), ProjectWatchEvent::Rejected { .. }));
        assert_eq!(watcher.last_good().document().tracks[0].notes().len(), 1);
        assert_eq!(watcher.poll(), ProjectWatchEvent::Unchanged);

        fs::write(fixture.root().join("score/main.mcore"), score(3)).expect("write repaired edit");
        assert_eq!(watcher.poll(), ProjectWatchEvent::Reloaded);
        assert_eq!(watcher.last_good().document().tracks[0].notes().len(), 3);
    }
}
