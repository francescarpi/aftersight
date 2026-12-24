//! Thin wrapper over the `git` CLI.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Which changes to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Working tree against HEAD (staged + unstaged).
    All,
    /// Index against HEAD.
    Staged,
    /// Working tree against the index (includes untracked files).
    Unstaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

impl Kind {
    pub fn letter(self) -> &'static str {
        match self {
            Kind::Modified => "M",
            Kind::Added => "A",
            Kind::Deleted => "D",
            Kind::Renamed => "R",
            Kind::Untracked => "?",
        }
    }

    fn from_code(c: char) -> Option<Kind> {
        match c {
            'M' | 'T' | 'U' => Some(Kind::Modified),
            'A' => Some(Kind::Added),
            'D' => Some(Kind::Deleted),
            'R' | 'C' => Some(Kind::Renamed),
            '?' => Some(Kind::Untracked),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub added: u32,
    pub deleted: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    pub path: String,
    /// Original path for renames/copies.
    pub orig_path: Option<String>,
    /// Porcelain status letters: index (`x`) and working tree (`y`).
    pub x: char,
    pub y: char,
    stats_all: Option<Stats>,
    stats_staged: Option<Stats>,
    stats_unstaged: Option<Stats>,
    /// Identifies the exact change against HEAD: the file's blob in HEAD plus its
    /// current content. If it changes, the diff the user reviewed is no longer valid.
    pub fingerprint: u64,
}

impl FileEntry {
    #[cfg(test)]
    pub fn for_test(path: &str, fingerprint: u64) -> Self {
        FileEntry {
            path: path.to_string(),
            orig_path: None,
            x: ' ',
            y: 'M',
            stats_all: None,
            stats_staged: None,
            stats_unstaged: None,
            fingerprint,
        }
    }

    pub fn is_untracked(&self) -> bool {
        self.x == '?'
    }

    pub fn in_scope(&self, scope: Scope) -> bool {
        match scope {
            Scope::All => true,
            Scope::Staged => !self.is_untracked() && self.x != ' ',
            Scope::Unstaged => self.y != ' ',
        }
    }

    pub fn kind(&self, scope: Scope) -> Kind {
        let code = match scope {
            Scope::Staged => self.x,
            Scope::Unstaged => self.y,
            Scope::All if self.x != ' ' => self.x,
            Scope::All => self.y,
        };
        Kind::from_code(code).unwrap_or(Kind::Modified)
    }

    /// Lines added/removed, `None` for binary files.
    pub fn stats(&self, scope: Scope) -> Option<Stats> {
        match scope {
            Scope::All => self.stats_all,
            Scope::Staged => self.stats_staged,
            Scope::Unstaged => self.stats_unstaged,
        }
    }

    /// Directory part of the path ("" for files at the root), with trailing slash.
    pub fn dir(&self) -> &str {
        match self.path.rfind('/') {
            Some(i) => &self.path[..=i],
            None => "",
        }
    }

    pub fn file_name(&self) -> &str {
        &self.path[self.dir().len()..]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub branch: String,
    pub head: Option<Commit>,
    pub files: Vec<FileEntry>,
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        // We only read, and poll: never get in the way of the user's or an agent's git.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not run git: {e}"))
}

fn git_ok(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = git(root, args)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Resolve the top-level directory of the repository containing `path`.
pub fn repo_root(path: &Path) -> Result<PathBuf, String> {
    let out = git_ok(path, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(out.trim()))
}

/// HEAD, or the empty tree when the repository has no commits yet.
fn base(root: &Path) -> String {
    match git_ok(root, &["rev-parse", "--verify", "-q", "HEAD"]) {
        Ok(_) => "HEAD".to_string(),
        Err(_) => git_ok(root, &["hash-object", "-t", "tree", "--stdin"])
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "4b825dc642cb6eb9a060e54bf8d69288fbee4904".to_string()),
    }
}

pub fn snapshot(root: &Path) -> Result<Snapshot, String> {
    let status = git_ok(
        root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    let base = base(root);
    let all = numstat(root, &["diff", "--numstat", "-z", "-M", &base]);
    let staged = numstat(root, &["diff", "--numstat", "-z", "-M", "--cached"]);
    let unstaged = numstat(root, &["diff", "--numstat", "-z"]);
    let base_blobs = git_ok(root, &["diff", "--raw", "-z", "--no-abbrev", "-M", &base])
        .map(|out| parse_raw(&out))
        .unwrap_or_default();

    let mut files = Vec::new();
    let mut entries = status.split('\0').filter(|s| !s.is_empty());
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let mut chars = entry.chars();
        let x = chars.next().unwrap_or(' ');
        let y = chars.next().unwrap_or(' ');
        let path = entry[3..].to_string();
        // With -z, renames/copies are followed by the original path as a separate entry.
        let orig_path = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            entries.next().map(str::to_string)
        } else {
            None
        };

        let (stats_all, stats_staged, stats_unstaged) = if x == '?' {
            let s = count_lines(&root.join(&path));
            (s, None, s)
        } else {
            (
                all.get(&path).copied().flatten(),
                staged.get(&path).copied().flatten(),
                unstaged.get(&path).copied().flatten(),
            )
        };
        let fingerprint = fingerprint(&root.join(&path), base_blobs.get(&path).map(String::as_str));
        files.push(FileEntry { path, orig_path, x, y, stats_all, stats_staged, stats_unstaged, fingerprint });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let branch = match git_ok(root, &["branch", "--show-current"]) {
        Ok(b) if !b.trim().is_empty() => b.trim().to_string(),
        _ => git_ok(root, &["rev-parse", "--short", "HEAD"])
            .map(|h| format!("({})", h.trim()))
            .unwrap_or_else(|_| "?".to_string()),
    };
    let head = git_ok(root, &["log", "-1", "--format=%h%x00%s"]).ok().and_then(|s| {
        let (hash, subject) = s.trim_end().split_once('\0')?;
        Some(Commit { hash: hash.to_string(), subject: subject.to_string() })
    });

    Ok(Snapshot { branch, head, files })
}

/// Path → blob id of the file in the base commit, from `git diff --raw -z --no-abbrev`.
/// Records look like `:100644 100644 <src> <dst> M\0path\0` (renames carry two paths).
fn parse_raw(out: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut parts = out.split('\0');
    while let Some(header) = parts.next() {
        let Some(header) = header.strip_prefix(':') else { continue };
        let fields: Vec<&str> = header.split(' ').collect();
        let (Some(src), Some(status)) = (fields.get(2), fields.get(4)) else { continue };
        let path = if status.starts_with('R') || status.starts_with('C') {
            let _old = parts.next();
            parts.next()
        } else {
            parts.next()
        };
        if let Some(path) = path {
            map.insert(path.to_string(), src.to_string());
        }
    }
    map
}

/// Hash of the base blob id and the file's current content (or its absence).
fn fingerprint(path: &Path, base_blob: Option<&str>) -> u64 {
    /// Bigger files are identified by size and modification time instead of content.
    const MAX_HASHED: u64 = 16 * 1024 * 1024;
    let mut h = std::hash::DefaultHasher::new();
    base_blob.hash(&mut h);
    match std::fs::metadata(path) {
        Err(_) => "<missing>".hash(&mut h),
        Ok(meta) if meta.len() > MAX_HASHED => {
            meta.len().hash(&mut h);
            meta.modified().ok().hash(&mut h);
        }
        Ok(_) => std::fs::read(path).ok().hash(&mut h),
    }
    h.finish()
}

/// The repository's `.git` directory (works for worktrees too).
pub fn git_dir(root: &Path) -> Result<PathBuf, String> {
    git_ok(root, &["rev-parse", "--absolute-git-dir"]).map(|s| PathBuf::from(s.trim()))
}

/// Parse `git diff --numstat -z`. Binary files map to `None`.
fn numstat(root: &Path, args: &[&str]) -> HashMap<String, Option<Stats>> {
    let mut map = HashMap::new();
    let Ok(out) = git_ok(root, args) else { return map };
    let mut parts = out.split('\0');
    while let Some(record) = parts.next() {
        let mut fields = record.splitn(3, '\t');
        let (Some(a), Some(d), Some(path)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        // Renames come as "a\td\t\0old\0new".
        let path = if path.is_empty() {
            let _old = parts.next();
            parts.next().unwrap_or_default()
        } else {
            path
        };
        let stats = match (a.parse(), d.parse()) {
            (Ok(added), Ok(deleted)) => Some(Stats { added, deleted }),
            _ => None,
        };
        map.insert(path.to_string(), stats);
    }
    map
}

fn count_lines(path: &Path) -> Option<Stats> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let mut lines = bytes.iter().filter(|&&b| b == b'\n').count() as u32;
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        lines += 1;
    }
    Some(Stats { added: lines, deleted: 0 })
}

/// Unified diff of one file for the given scope.
pub fn file_diff(root: &Path, file: &FileEntry, scope: Scope) -> Result<String, String> {
    let common = ["diff", "--no-color", "--no-ext-diff", "-M"];
    if file.is_untracked() {
        // Diff against an empty file. Exit code 1 means "differences found".
        let mut args = common.to_vec();
        args.extend(["--no-index", "--", "/dev/null", &file.path]);
        let out = git(root, &args)?;
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }

    let base;
    let mut args = common.to_vec();
    match scope {
        Scope::All => {
            base = self::base(root);
            args.push(&base);
        }
        Scope::Staged => args.push("--cached"),
        Scope::Unstaged => {}
    }
    args.push("--");
    if let Some(orig) = &file.orig_path {
        args.push(orig);
    }
    args.push(&file.path);
    git_ok(root, &args)
}

/// The new side of a file as `scope` sees it: the index for Staged, the working tree
/// otherwise. Used to show unchanged lines around the hunks.
pub fn new_side(root: &Path, path: &str, scope: Scope) -> Result<String, String> {
    match scope {
        Scope::Staged => git_ok(root, &["show", &format!(":{path}")]),
        Scope::All | Scope::Unstaged => std::fs::read(root.join(path))
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|e| e.to_string()),
    }
}

/// The contents of a file before and after the change `scope` shows; `None` where it does not
/// exist.
pub fn sides(root: &Path, file: &FileEntry, scope: Scope) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let blob = |spec: String| {
        let out = git(root, &["cat-file", "blob", &spec]).ok()?;
        out.status.success().then_some(out.stdout)
    };
    let index = || blob(format!(":0:{}", file.path));
    let old = match scope {
        _ if file.is_untracked() => None,
        Scope::Unstaged => index(),
        Scope::All | Scope::Staged => {
            blob(format!("{}:{}", base(root), file.orig_path.as_ref().unwrap_or(&file.path)))
        }
    };
    let new = match scope {
        Scope::Staged => index(),
        Scope::All | Scope::Unstaged => std::fs::read(root.join(&file.path)).ok(),
    };
    (old, new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{TempRepo, numbered, numbered_with};

    fn entry<'a>(snap: &'a Snapshot, path: &str) -> &'a FileEntry {
        snap.files.iter().find(|f| f.path == path).unwrap_or_else(|| panic!("{path} not in snapshot"))
    }

    /// A repository with one change of each kind:
    /// - `mod.txt` modified, not staged
    /// - `staged.txt` modified and staged, then modified again
    /// - `old.txt` renamed to `new.txt` (staged)
    /// - `gone.txt` deleted
    /// - `fresh.txt` untracked
    fn repo_with_changes() -> TempRepo {
        let repo = TempRepo::new();
        repo.write("mod.txt", &numbered(5));
        repo.write("staged.txt", &numbered(5));
        repo.write("old.txt", &numbered(30));
        repo.write("gone.txt", "bye\n");
        repo.commit_all("init");

        repo.write("mod.txt", &numbered_with(5, &[(2, "changed")]));
        repo.write("staged.txt", &numbered_with(5, &[(1, "staged")]));
        repo.git(&["add", "staged.txt"]);
        repo.write("staged.txt", &numbered_with(5, &[(1, "staged"), (5, "unstaged")]));
        repo.git(&["mv", "old.txt", "new.txt"]);
        repo.remove("gone.txt");
        repo.write("fresh.txt", "one\ntwo\n");
        repo
    }

    #[test]
    fn snapshot_kinds_and_scopes() {
        let repo = repo_with_changes();
        let snap = snapshot(&repo.root()).unwrap();
        assert_eq!(snap.branch, "main");
        assert_eq!(snap.head.as_ref().map(|c| c.subject.as_str()), Some("init"));

        let m = entry(&snap, "mod.txt");
        assert_eq!(m.kind(Scope::All), Kind::Modified);
        assert!(m.in_scope(Scope::Unstaged) && !m.in_scope(Scope::Staged));
        assert_eq!(m.stats(Scope::All), Some(Stats { added: 1, deleted: 1 }));

        let s = entry(&snap, "staged.txt");
        assert!(s.in_scope(Scope::Staged) && s.in_scope(Scope::Unstaged));
        assert_eq!(s.stats(Scope::All), Some(Stats { added: 2, deleted: 2 }));
        assert_eq!(s.stats(Scope::Staged), Some(Stats { added: 1, deleted: 1 }));

        let r = entry(&snap, "new.txt");
        assert_eq!(r.kind(Scope::Staged), Kind::Renamed);
        assert_eq!(r.orig_path.as_deref(), Some("old.txt"));

        assert_eq!(entry(&snap, "gone.txt").kind(Scope::All), Kind::Deleted);

        let u = entry(&snap, "fresh.txt");
        assert_eq!(u.kind(Scope::All), Kind::Untracked);
        assert!(u.is_untracked() && !u.in_scope(Scope::Staged) && u.in_scope(Scope::Unstaged));
    }

    #[test]
    fn diff_per_scope() {
        let repo = repo_with_changes();
        let root = repo.root();
        let snap = snapshot(&root).unwrap();
        let s = entry(&snap, "staged.txt");

        let staged = file_diff(&root, s, Scope::Staged).unwrap();
        assert!(staged.contains("+staged") && !staged.contains("+unstaged"));
        let unstaged = file_diff(&root, s, Scope::Unstaged).unwrap();
        assert!(unstaged.contains("+unstaged") && !unstaged.contains("+staged"));
        let all = file_diff(&root, s, Scope::All).unwrap();
        assert!(all.contains("+staged") && all.contains("+unstaged"));
    }

    #[test]
    fn diff_of_untracked_rename_and_delete() {
        let repo = repo_with_changes();
        let root = repo.root();
        let snap = snapshot(&root).unwrap();

        let fresh = crate::diff::parse(&file_diff(&root, entry(&snap, "fresh.txt"), Scope::All).unwrap());
        let lines: Vec<_> = fresh.hunks[0].lines.iter().map(|l| (l.kind, l.text.as_str())).collect();
        assert_eq!(lines, vec![(crate::diff::LineKind::Add, "one"), (crate::diff::LineKind::Add, "two")]);

        // A pure rename has no content changes.
        let renamed = crate::diff::parse(&file_diff(&root, entry(&snap, "new.txt"), Scope::All).unwrap());
        assert!(renamed.hunks.is_empty() && !renamed.binary);

        let gone = crate::diff::parse(&file_diff(&root, entry(&snap, "gone.txt"), Scope::All).unwrap());
        assert_eq!(gone.hunks[0].lines[0].kind, crate::diff::LineKind::Del);
        assert!(!crate::diff::has_both_sides(&gone));
    }

    #[test]
    fn new_side_follows_the_scope() {
        let repo = repo_with_changes();
        let root = repo.root();
        let index = new_side(&root, "staged.txt", Scope::Staged).unwrap();
        let work = new_side(&root, "staged.txt", Scope::Unstaged).unwrap();
        assert_eq!(index, numbered_with(5, &[(1, "staged")]));
        assert_eq!(work, numbered_with(5, &[(1, "staged"), (5, "unstaged")]));
        assert_eq!(new_side(&root, "staged.txt", Scope::All).unwrap(), work);
    }

    #[test]
    fn repository_without_commits() {
        let repo = TempRepo::new();
        repo.write("a.txt", "hello\n");
        repo.git(&["add", "a.txt"]);
        let root = repo.root();
        let snap = snapshot(&root).unwrap();
        assert!(snap.head.is_none());
        let a = entry(&snap, "a.txt");
        assert_eq!(a.kind(Scope::Staged), Kind::Added);
        let d = crate::diff::parse(&file_diff(&root, a, Scope::All).unwrap());
        assert_eq!(d.hunks[0].lines[0].text, "hello");
    }

    #[test]
    fn repo_root_from_a_subfolder() {
        let repo = TempRepo::new();
        repo.write("deep/er/f.txt", "x\n");
        // On Windows git writes `C:/…`, the same folder as the canonical `\\?\C:\…`.
        assert_eq!(repo_root(&repo.path().join("deep/er")).unwrap().canonicalize().unwrap(), repo.root());
    }

    #[test]
    fn parses_raw_records() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let z = "0".repeat(40);
        let out = format!(
            ":100644 100644 {a} {z} M\0src/main.rs\0:100644 100644 {b} {z} R087\0old.rs\0new.rs\0:000000 100644 {z} {z} A\0added.rs\0"
        );
        let map = parse_raw(&out);
        assert_eq!(map["src/main.rs"], a);
        assert_eq!(map["new.rs"], b);
        assert_eq!(map["added.rs"], z);
        assert!(!map.contains_key("old.rs"));
    }
}
