//! Background threads: everything that runs `git` or highlights code happens here,
//! so the UI thread never waits.
//!
//! - The *status* thread reads the repository state (file list, branch…).
//! - The *diff* thread loads, parses and highlights one file at a time. The file the
//!   user selected always goes first; neighbours are prefetched afterwards.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::diff::{self, FileDiff};
use crate::git::{self, FileEntry, Scope, Snapshot};
use crate::highlight::Highlighter;
use crate::images::Images;

/// Identifies a diff: which file, seen through which scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiffKey {
    pub path: String,
    pub scope: Scope,
}

/// A parsed and highlighted diff, ready to draw.
pub struct LoadedDiff {
    pub key: DiffKey,
    /// Hash of the raw `git diff` output, to detect changes cheaply.
    pub raw_hash: u64,
    pub diff: FileDiff,
    /// Both versions, when the file is a picture.
    pub images: Option<Images>,
    pub language: String,
    /// `theme::style_gen()` when it was highlighted.
    pub style: u64,
}

/// Called from the background threads when they have sent something: it wakes up the
/// frontend (egui's `request_repaint`, or the terminal's event loop).
pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub enum Event {
    Snapshot { root: PathBuf, result: Result<Snapshot, String> },
    Diff { root: PathBuf, result: Result<Arc<LoadedDiff>, String>, key: DiffKey },
}

struct DiffJob {
    root: PathBuf,
    file: FileEntry,
    scope: Scope,
    /// Hash of the version the UI already has, if any.
    known_hash: Option<u64>,
    prefetch: bool,
}

impl DiffJob {
    fn key(&self) -> DiffKey {
        DiffKey { path: self.file.path.clone(), scope: self.scope }
    }
}

pub struct Worker {
    status_tx: Sender<PathBuf>,
    diff_tx: Sender<DiffJob>,
    events: Receiver<Event>,
}

impl Worker {
    pub fn spawn(wake: Waker) -> Self {
        let (event_tx, events) = mpsc::channel();

        let (status_tx, status_rx) = mpsc::channel::<PathBuf>();
        {
            let tx = event_tx.clone();
            let wake = wake.clone();
            thread::Builder::new()
                .name("git-status".into())
                .spawn(move || {
                    while let Ok(mut root) = status_rx.recv() {
                        // Only the latest request matters.
                        while let Ok(newer) = status_rx.try_recv() {
                            root = newer;
                        }
                        let result = git::snapshot(&root);
                        if tx.send(Event::Snapshot { root, result }).is_err() {
                            return;
                        }
                        wake();
                    }
                })
                .expect("spawn git-status thread");
        }

        let (diff_tx, diff_rx) = mpsc::channel::<DiffJob>();
        thread::Builder::new()
            .name("git-diff".into())
            .spawn(move || diff_loop(diff_rx, event_tx, wake))
            .expect("spawn git-diff thread");

        Self { status_tx, diff_tx, events }
    }

    pub fn request_snapshot(&self, root: PathBuf) {
        let _ = self.status_tx.send(root);
    }

    pub fn request_diff(&self, root: PathBuf, file: FileEntry, scope: Scope, known_hash: Option<u64>, prefetch: bool) {
        let _ = self.diff_tx.send(DiffJob { root, file, scope, known_hash, prefetch });
    }

    pub fn try_recv(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }
}

fn diff_loop(rx: Receiver<DiffJob>, tx: Sender<Event>, wake: Waker) {
    let highlighter = Highlighter::new();
    let mut pending: VecDeque<DiffJob> = VecDeque::new();

    let add = |pending: &mut VecDeque<DiffJob>, job: DiffJob| {
        if job.prefetch {
            if !pending.iter().any(|j| j.key() == job.key()) {
                pending.push_back(job);
            }
        } else {
            // A new selection supersedes older selections, but not prefetches.
            pending.retain(|j| j.prefetch && j.key() != job.key());
            pending.push_front(job);
        }
    };

    // Diffs whose whole file (for expanding folds) is still to be highlighted. It can take
    // a while on big files, so the diff is sent first and this waits for an idle moment.
    let mut sources: VecDeque<(PathBuf, Scope, Arc<LoadedDiff>)> = VecDeque::new();

    loop {
        if pending.is_empty() && sources.is_empty() {
            match rx.recv() {
                Ok(job) => add(&mut pending, job),
                Err(_) => return,
            }
        }
        while let Ok(job) = rx.try_recv() {
            add(&mut pending, job);
        }

        let event = if let Some(job) = pending.pop_front() {
            let key = job.key();
            let root = job.root.clone();
            match git::file_diff(&job.root, &job.file, job.scope) {
                Err(e) => Event::Diff { root, key, result: Err(e) },
                Ok(raw) => {
                    let raw_hash = hash(&raw);
                    if job.known_hash == Some(raw_hash) {
                        // Identical to what the UI already shows: nothing to send.
                        continue;
                    }
                    let style = crate::theme::style_gen();
                    let mut parsed = diff::parse(&raw);
                    highlighter.highlight(&mut parsed, &key.path);
                    let images = if parsed.binary { Images::load(&job.root, &job.file, job.scope) } else { None };
                    let format = images.as_ref().and_then(|i| i.shown().last()).map(|p| p.format.to_owned());
                    let loaded = Arc::new(LoadedDiff {
                        language: format.unwrap_or_else(|| highlighter.language(&key.path, &parsed)),
                        images,
                        key: key.clone(),
                        raw_hash,
                        diff: parsed,
                        style,
                    });
                    // An older version of this diff must not overwrite this one.
                    sources.retain(|(_, _, l)| l.key != key);
                    if diff::has_both_sides(&loaded.diff) {
                        let entry = (root.clone(), job.scope, loaded.clone());
                        if job.prefetch { sources.push_back(entry) } else { sources.push_front(entry) }
                    }
                    Event::Diff { root, key, result: Ok(loaded) }
                }
            }
        } else if let Some((root, scope, loaded)) = sources.pop_front() {
            let Ok(text) = git::new_side(&root, &loaded.key.path, scope) else { continue };
            let mut diff = loaded.diff.clone();
            diff.source = highlighter.highlight_source(&text, &loaded.key.path);
            let longest = diff.source.iter().map(|l| l.text.chars().count()).max().unwrap_or(0);
            diff.max_chars = diff.max_chars.max(longest);
            let key = loaded.key.clone();
            let with_source = LoadedDiff {
                key: key.clone(),
                raw_hash: loaded.raw_hash,
                diff,
                images: None,
                language: loaded.language.clone(),
                style: loaded.style,
            };
            Event::Diff { root, key, result: Ok(Arc::new(with_source)) }
        } else {
            continue;
        };
        if tx.send(event).is_err() {
            return;
        }
        wake();
    }
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}
