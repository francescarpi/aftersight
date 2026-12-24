//! Helpers for tests: throwaway git repositories in a temporary folder.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A git repository in a temporary folder, removed when dropped.
pub struct TempRepo {
    dir: tempfile::TempDir,
}

impl TempRepo {
    /// An empty repository on branch `main`.
    pub fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("aftersight-test-").tempdir().expect("temp dir");
        let repo = TempRepo { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        repo
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The canonical root, as `git rev-parse --show-toplevel` reports it (on macOS the
    /// temporary folder is reached through a symlink).
    pub fn root(&self) -> PathBuf {
        self.path().canonicalize().expect("canonical path")
    }

    /// Run git in the repository and return its stdout; panics if it fails. Commits use a
    /// fixed identity and skip the user's hooks.
    pub fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-c", "core.hooksPath=/dev/null"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let full = self.path().join(path);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create dirs");
        }
        std::fs::write(full, content).expect("write file");
    }

    pub fn remove(&self, path: &str) {
        std::fs::remove_file(self.path().join(path)).expect("remove file");
    }

    /// Stage everything and commit it.
    pub fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
}

/// `n` numbered lines: "line 1\nline 2\n…".
pub fn numbered(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

/// `numbered(n)` with line `at` (1-based) replaced by `with`.
pub fn numbered_with(n: usize, at: &[(usize, &str)]) -> String {
    (1..=n)
        .map(|i| match at.iter().find(|(l, _)| *l == i) {
            Some((_, text)) => format!("{text}\n"),
            None => format!("line {i}\n"),
        })
        .collect()
}
