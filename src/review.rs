//! "Reviewed" marks: which changed files the user has already looked at.
//!
//! A mark stores the file's fingerprint at the moment it was reviewed. When the
//! fingerprint changes (the file was edited again, or its base in HEAD moved), the
//! mark is dropped and the file is flagged as "changed since review".
//!
//! Marks are saved per repository in `<git dir>/aftersight/reviewed`, one
//! `<fingerprint hex>\t<path>` line per file.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::git::FileEntry;

#[derive(Default)]
pub struct Reviews {
    marks: HashMap<String, u64>,
    /// Files whose mark was dropped because they changed after being reviewed.
    changed: HashSet<String>,
    file: Option<PathBuf>,
}

impl Reviews {
    /// Load the marks of the repository whose `.git` directory is `git_dir`.
    pub fn load(git_dir: Option<PathBuf>) -> Self {
        if let Some(dir) = &git_dir {
            migrate_old_dir(dir);
        }
        let file = git_dir.map(|d| d.join(DIR).join("reviewed"));
        let marks = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|text| parse(&text))
            .unwrap_or_default();
        Self { marks, changed: HashSet::new(), file }
    }

    pub fn is_reviewed(&self, f: &FileEntry) -> bool {
        self.marks.get(&f.path) == Some(&f.fingerprint)
    }

    pub fn changed_since_review(&self, f: &FileEntry) -> bool {
        self.changed.contains(&f.path)
    }

    pub fn set(&mut self, f: &FileEntry, reviewed: bool) {
        if reviewed {
            self.marks.insert(f.path.clone(), f.fingerprint);
            self.changed.remove(&f.path);
        } else {
            self.marks.remove(&f.path);
        }
        self.save();
    }

    /// Mark all these files as reviewed, saving once.
    pub fn mark_all(&mut self, files: &[FileEntry]) {
        for f in files {
            self.marks.insert(f.path.clone(), f.fingerprint);
            self.changed.remove(&f.path);
        }
        self.save();
    }

    /// Reconcile with the current list of changed files: drop marks of files that
    /// changed (flagging them) or that are no longer changed at all.
    pub fn sync(&mut self, files: &[FileEntry]) {
        let current: HashMap<&str, u64> = files.iter().map(|f| (f.path.as_str(), f.fingerprint)).collect();
        let before = self.marks.len();
        let mut changed = Vec::new();
        self.marks.retain(|path, fp| match current.get(path.as_str()) {
            Some(now) if now == fp => true,
            Some(_) => {
                changed.push(path.clone());
                false
            }
            None => false,
        });
        self.changed.extend(changed);
        self.changed.retain(|p| current.contains_key(p.as_str()));
        if self.marks.len() != before {
            self.save();
        }
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        let mut lines: Vec<String> = self.marks.iter().map(|(p, fp)| format!("{fp:016x}\t{p}")).collect();
        lines.sort();
        let result = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(file, lines.join("\n") + "\n"));
        if let Err(e) = result {
            eprintln!("could not save review marks to {}: {e}", file.display());
        }
    }
}

/// Folder inside `.git` where the app keeps its data.
pub const DIR: &str = "aftersight";

/// The app used to be called "what-ia-did": move its folder to the new name.
fn migrate_old_dir(git_dir: &std::path::Path) {
    let old = git_dir.join("what-ia-did");
    let new = git_dir.join(DIR);
    if old.is_dir() && !new.exists() {
        if let Err(e) = std::fs::rename(&old, &new) {
            eprintln!("could not move {} to {}: {e}", old.display(), new.display());
        }
    }
}

fn parse(text: &str) -> HashMap<String, u64> {
    text.lines()
        .filter_map(|line| {
            let (fp, path) = line.split_once('\t')?;
            Some((path.to_string(), u64::from_str_radix(fp, 16).ok()?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, fingerprint: u64) -> FileEntry {
        FileEntry::for_test(path, fingerprint)
    }

    #[test]
    fn mark_survives_until_the_file_changes() {
        let mut r = Reviews::default();
        let a = entry("a.rs", 1);
        r.set(&a, true);
        r.sync(&[entry("a.rs", 1)]);
        assert!(r.is_reviewed(&entry("a.rs", 1)));
        assert!(!r.changed_since_review(&a));

        // The file is edited: the mark goes away and it is flagged.
        let edited = entry("a.rs", 2);
        r.sync(&[edited.clone()]);
        assert!(!r.is_reviewed(&edited));
        assert!(r.changed_since_review(&edited));

        // Reviewing it again clears the flag.
        r.set(&edited, true);
        assert!(r.is_reviewed(&edited));
        assert!(!r.changed_since_review(&edited));
    }

    #[test]
    fn marks_of_files_no_longer_changed_are_dropped() {
        let mut r = Reviews::default();
        r.set(&entry("gone.rs", 7), true);
        r.sync(&[]);
        assert!(r.marks.is_empty());
        // If it changes again later with the same content, it is not reviewed.
        assert!(!r.is_reviewed(&entry("gone.rs", 7)));
    }

    #[test]
    fn migrates_marks_from_the_old_folder() {
        let dir = std::env::temp_dir().join(format!("aftersight-migrate-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("what-ia-did")).unwrap();
        std::fs::write(dir.join("what-ia-did").join("reviewed"), "0000000000000abc\tsrc/x.rs\n").unwrap();
        let loaded = Reviews::load(Some(dir.clone()));
        assert!(loaded.is_reviewed(&entry("src/x.rs", 0xabc)));
        assert!(dir.join(DIR).join("reviewed").exists());
        assert!(!dir.join("what-ia-did").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("aftersight-test-{}", std::process::id()));
        let mut r = Reviews::load(Some(dir.clone()));
        r.set(&entry("src/x.rs", 0xabc), true);
        let loaded = Reviews::load(Some(dir.clone()));
        assert!(loaded.is_reviewed(&entry("src/x.rs", 0xabc)));
        let _ = std::fs::remove_dir_all(dir);
    }
}
