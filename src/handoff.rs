//! The conversation between a coding agent and the person reviewing its changes.
//!
//! It goes through small files in `<git dir>/aftersight/`, next to the review marks, so the
//! window and the agent's side (`aftersight wait`, the MCP server) need no connection:
//!
//! - `reviewed`: the marks (see `review.rs`); written by the window.
//! - `request.json`: an agent is waiting, and what it says it did. Rewritten while it waits,
//!   so an old one means the agent is gone.
//! - `drafts.json`: the reviewer's comments until they end the review; only the window uses it,
//!   except that an agent is never told "approved" while there are some.
//! - `feedback.json`: the comments of a review that ended, for the agent waiting; its side
//!   removes them once delivered.
//! - `approved.json`: the reviewer ended the review with every file reviewed and no comments:
//!   the fingerprint of each file, so it only counts for exactly those changes.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::diff::FileDiff;
use crate::git::{self, FileEntry};
use crate::review::{self, Reviews};

/// How often the agent's side looks at the repository.
const POLL: Duration = Duration::from_secs(1);
/// How often a waiting agent renews its request.
const RENEW: Duration = Duration::from_secs(10);
/// A request not renewed for this long is from an agent that is gone. Longer than `RENEW`
/// because MCP clients wait in several calls, with the model thinking in between.
const REQUEST_TTL: Duration = Duration::from_secs(60);
/// Failed looks in a row (git busy, for example) before giving up.
const MAX_ERRORS: u32 = 5;
/// Lines of code quoted to the agent with a comment.
const MAX_QUOTE: usize = 20;

/// Lines of one side of a diff, with their text: the numbers alone say nothing once the
/// file changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    /// Deleted lines, numbered as in the old version of the file.
    pub old: bool,
    pub start: u32,
    pub end: u32,
    pub code: String,
}

impl Lines {
    /// Line `no` (with this text) is one of them.
    pub fn covers(&self, old: bool, no: u32, text: &str) -> bool {
        self.old == old
            && (self.start..=self.end).contains(&no)
            && self.code.split('\n').nth((no - self.start) as usize) == Some(text)
    }

    /// Follow the code to where it is now in `diff`, if it moved. True if it did.
    pub fn follow(&mut self, diff: &FileDiff) -> bool {
        match diff.find_lines(self.old, self.start, &self.code) {
            Some(start) if start != self.start => {
                self.end = start + (self.end - self.start);
                self.start = start;
                true
            }
            _ => false,
        }
    }
}

/// A comment on the whole change (no path), on a file, or on some of its lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comment {
    pub path: String,
    pub lines: Option<Lines>,
    pub text: String,
}

impl Comment {
    /// Both are on the same thing, whatever they say.
    pub fn same_place(&self, other: &Comment) -> bool {
        let key = |c: &Comment| c.lines.as_ref().map(|l| (l.old, l.start, l.end));
        self.path == other.path && key(self) == key(other)
    }

    /// What it is on: "src/a.rs, lines 3-5".
    pub fn place(&self) -> String {
        let path = if self.path.is_empty() { "The whole change" } else { &self.path };
        let Some(l) = &self.lines else { return path.to_owned() };
        let kind = if l.old { "deleted line" } else { "line" };
        if l.start == l.end {
            format!("{path}, {kind} {}", l.start)
        } else {
            format!("{path}, {kind}s {}-{}", l.start, l.end)
        }
    }

    fn to_json(&self) -> Value {
        let mut v = json!({ "path": self.path, "text": self.text });
        if let Some(l) = &self.lines {
            v["lines"] = json!({ "old": l.old, "start": l.start, "end": l.end, "code": l.code });
        }
        v
    }

    fn from_json(v: &Value) -> Option<Self> {
        let text = |v: &Value, key: &str| v[key].as_str().map(str::to_owned);
        let number = |v: &Value, key: &str| v[key].as_u64().and_then(|n| u32::try_from(n).ok());
        let lines = match &v["lines"] {
            Value::Null => None,
            l => {
                let (start, end) = (number(l, "start")?, number(l, "end")?);
                (start <= end).then_some(())?;
                Some(Lines { old: l["old"] == true, start, end, code: text(l, "code")? })
            }
        };
        Some(Comment { path: text(v, "path")?, lines, text: text(v, "text")? })
    }
}

// ---------- files ----------

fn read_comments(file: &Path) -> Vec<Comment> {
    let Some(Value::Array(items)) = read_json(file) else { return Vec::new() };
    items.iter().filter_map(Comment::from_json).collect()
}

/// Write the comments, or remove the file if there are none.
fn write_comments(file: &Path, comments: &[Comment]) -> Result<(), String> {
    if comments.is_empty() {
        return remove(file);
    }
    write_json(file, &comments.iter().map(Comment::to_json).collect())
}

fn read_json(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

/// Written aside and renamed, so the other side never reads half a file.
fn write_json(file: &Path, value: &Value) -> Result<(), String> {
    let write = || {
        std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
        let tmp = file.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, value.to_string())?;
        std::fs::rename(&tmp, file)
    };
    write().map_err(|e: std::io::Error| format!("could not write {}: {e}", file.display()))
}

fn remove(file: &Path) -> Result<(), String> {
    match std::fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("could not remove {}: {e}", file.display())),
        _ => Ok(()),
    }
}

/// What an approval is for: the exact content of each file.
fn fingerprints(files: &[FileEntry]) -> Value {
    files.iter().map(|f| (f.path.clone(), Value::from(format!("{:016x}", f.fingerprint)))).collect()
}

// ---------- the window's side ----------

/// What a window knows about the agent, and the comments being written for it.
#[derive(Default)]
pub struct Handoff {
    dir: Option<PathBuf>,
    /// An agent is waiting for the review: its summary of the changes (may be empty).
    pub request: Option<String>,
    /// Comments the agent does not have yet, at most one on the same place.
    pub drafts: Vec<Comment>,
    /// Comments sent that no agent has picked up yet.
    pub undelivered: usize,
}

impl Handoff {
    pub fn load(git_dir: Option<PathBuf>) -> Self {
        let dir = git_dir.map(|d| d.join(review::DIR));
        let drafts = dir.as_ref().map(|d| read_comments(&d.join("drafts.json"))).unwrap_or_default();
        let mut h = Handoff { dir, drafts, ..Default::default() };
        h.poll();
        h
    }

    /// Look again at what the agent's side changes.
    pub fn poll(&mut self) {
        let Some(dir) = &self.dir else { return };
        let file = dir.join("request.json");
        let age = std::fs::metadata(&file).and_then(|m| m.modified()).ok().map(|t| t.elapsed().unwrap_or_default());
        self.request = age
            .filter(|a| *a < REQUEST_TTL)
            .and_then(|_| read_json(&file))
            .map(|v| v["summary"].as_str().unwrap_or_default().to_owned());
        self.undelivered = read_comments(&dir.join("feedback.json")).len();
    }

    /// The draft on the same place as `comment`.
    pub fn draft(&self, comment: &Comment) -> Option<&Comment> {
        self.drafts.iter().find(|c| c.same_place(comment))
    }

    /// Keep `comment` as a draft, instead of the one on the same place if there is one; with
    /// an empty text, just remove that one.
    pub fn set_draft(&mut self, mut comment: Comment) -> Result<(), String> {
        self.reopen()?;
        comment.text = comment.text.trim().to_owned();
        match self.drafts.iter().position(|c| c.same_place(&comment)) {
            Some(i) if comment.text.is_empty() => drop(self.drafts.remove(i)),
            Some(i) => self.drafts[i] = comment,
            None if comment.text.is_empty() => return Ok(()),
            None => self.drafts.push(comment),
        }
        self.save_drafts()
    }

    /// The diff of `path` was read again: keep its drafts on the lines they were written for.
    pub fn follow(&mut self, path: &str, diff: &FileDiff) -> Result<(), String> {
        let mut moved = false;
        for l in self.drafts.iter_mut().filter(|c| c.path == path).filter_map(|c| c.lines.as_mut()) {
            moved |= l.follow(diff);
        }
        if moved { self.save_drafts() } else { Ok(()) }
    }

    fn save_drafts(&self) -> Result<(), String> {
        self.dir.as_ref().map_or(Ok(()), |d| write_comments(&d.join("drafts.json"), &self.drafts))
    }

    /// Hand the drafts to the agent.
    pub fn send(&mut self) -> Result<(), String> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let file = dir.join("feedback.json");
        let mut all = read_comments(&file);
        all.extend(self.drafts.iter().cloned());
        self.reopen()?;
        write_comments(&file, &all)?;
        self.undelivered = all.len();
        self.drafts.clear();
        self.save_drafts()
    }

    /// Tell the agent that `files`, every changed one, are reviewed and there is nothing to say.
    pub fn approve(&self, files: &[FileEntry]) -> Result<(), String> {
        self.dir.as_ref().map_or(Ok(()), |d| write_json(&d.join("approved.json"), &fingerprints(files)))
    }

    /// The user went on reviewing: an earlier approval no longer counts.
    pub fn reopen(&self) -> Result<(), String> {
        self.dir.as_ref().map_or(Ok(()), |d| remove(&d.join("approved.json")))
    }
}

// ---------- the agent's side ----------

/// How a review is going.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Files with changes.
    pub files: Vec<String>,
    /// The ones still to review.
    pub pending: Vec<String>,
    /// Comments of a review that ended, not delivered yet.
    pub feedback: Vec<Comment>,
    /// Comments so far in a review that has not ended.
    pub drafts: usize,
    /// The user ended the review approving exactly these changes.
    pub approved: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Approved,
    ChangesRequested,
    NothingToReview,
    Pending,
}

impl Status {
    pub fn outcome(&self) -> Outcome {
        if !self.feedback.is_empty() {
            Outcome::ChangesRequested
        } else if self.files.is_empty() {
            Outcome::NothingToReview
        } else if self.approved && self.pending.is_empty() && self.drafts == 0 {
            Outcome::Approved
        } else {
            Outcome::Pending
        }
    }

    pub fn reviewed(&self) -> usize {
        self.files.len() - self.pending.len()
    }

    /// What to tell the agent.
    pub fn message(&self) -> String {
        let list = |files: &[String]| files.iter().map(|f| format!("- {f}\n")).collect::<String>();
        match self.outcome() {
            Outcome::Approved => format!(
                "Review complete: the user has reviewed every changed file ({}) in AfterSight.\n{}\
                 Suggest committing and pushing exactly these changes. Do not commit or push until the user \
                 agrees, unless they already told you to. If any file changes first, it needs a new review.",
                self.files.len(),
                list(&self.files)
            ),
            Outcome::ChangesRequested => {
                let mut sorted: Vec<&Comment> = self.feedback.iter().collect();
                sorted.sort_by_key(|c| (&c.path, c.lines.as_ref().map(|l| l.start)));
                let mut comments = String::new();
                for c in sorted {
                    comments += &format!("## {}\n", c.place());
                    if let Some(l) = &c.lines {
                        comments.extend(l.code.split('\n').take(MAX_QUOTE).map(|line| format!("> {line}\n")));
                        if l.code.split('\n').count() > MAX_QUOTE {
                            comments += "> …\n";
                        }
                        comments.push('\n');
                    }
                    comments += &format!("{}\n\n", c.text);
                }
                let quoted = self.feedback.iter().any(|c| c.lines.is_some());
                let note = if quoted { "Quoted code is what the comment is on; go by it if line numbers have moved.\n" } else { "" };
                // Files with comments go back to pending; any other pending file was not reviewed.
                let unseen: Vec<String> =
                    self.pending.iter().filter(|p| !self.feedback.iter().any(|c| &c.path == *p)).cloned().collect();
                let (intro, unseen) = if unseen.is_empty() {
                    ("The user reviewed the changes in AfterSight and has comments", String::new())
                } else {
                    (
                        "The user ended the review before going through every file, and has comments",
                        format!("Not reviewed yet:\n{}\n", list(&unseen)),
                    )
                };
                format!(
                    "{intro}:\n\n{comments}{note}{unseen}\
                     Address them, then ask for a review again. Do not commit yet."
                )
            }
            Outcome::NothingToReview => "There is nothing to review: the repository has no uncommitted changes.".into(),
            Outcome::Pending => {
                let mut text = format!("{} of {} changed files reviewed.", self.reviewed(), self.files.len());
                if !self.pending.is_empty() {
                    text += &format!(" Still to review:\n{}", list(&self.pending));
                }
                if self.pending.is_empty() {
                    text += " The user has not ended the review yet: they do it with \"Close and notify agent\".";
                }
                if self.drafts > 0 {
                    text += "\nThe user is leaving comments: you get them when they end the review.";
                }
                text.trim_end().to_owned()
            }
        }
    }
}

/// A repository as seen from the agent's side.
pub struct Review {
    root: PathBuf,
    git_dir: PathBuf,
}

impl Review {
    /// `path` is the repository or any folder inside it.
    pub fn of(path: &Path) -> Result<Self, String> {
        let root =
            git::repo_root(path).map_err(|e| format!("{} is not a git repository: {e}", path.display()))?;
        Ok(Review { git_dir: git::git_dir(&root)?, root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn file(&self, name: &str) -> PathBuf {
        self.git_dir.join(review::DIR).join(name)
    }

    /// Read everything again. Marks only count for the exact content that was reviewed.
    pub fn status(&self) -> Result<Status, String> {
        let snapshot = git::snapshot(&self.root)?;
        let reviews = Reviews::load(Some(self.git_dir.clone()));
        let paths = |pending_only: bool| {
            snapshot
                .files
                .iter()
                .filter(|f| !pending_only || !reviews.is_reviewed(f))
                .map(|f| f.path.clone())
                .collect::<Vec<_>>()
        };
        Ok(Status {
            files: paths(false),
            pending: paths(true),
            feedback: read_comments(&self.file("feedback.json")),
            drafts: read_comments(&self.file("drafts.json")).len(),
            approved: read_json(&self.file("approved.json")).is_some_and(|v| v == fingerprints(&snapshot.files)),
        })
    }

    /// Tell the window that an agent is waiting. Without a summary, the last one stays.
    pub fn request(&self, summary: Option<&str>) -> Result<(), String> {
        let file = self.file("request.json");
        let summary = match summary {
            Some(s) => s.to_owned(),
            None => read_json(&file).and_then(|v| v["summary"].as_str().map(str::to_owned)).unwrap_or_default(),
        };
        write_json(&file, &json!({ "summary": summary }))
    }

    /// The agent is no longer waiting.
    pub fn withdraw(&self) {
        let _ = remove(&self.file("request.json"));
    }

    /// `status` reached the agent: its comments are not delivered again (any sent in the
    /// meantime stay for next time).
    pub fn delivered(&self, status: &Status) {
        let file = self.file("feedback.json");
        let now = read_comments(&file);
        let _ = write_comments(&file, now.get(status.feedback.len()..).unwrap_or_default());
    }

    /// Wait until there is something to tell the agent, `timeout` passes or `cancelled`
    /// says so; then the outcome is still `Pending`. `progress` is called when it moves.
    pub fn wait(
        &self,
        timeout: Option<Duration>,
        cancelled: impl Fn() -> bool,
        mut progress: impl FnMut(&Status),
    ) -> Result<Status, String> {
        let start = Instant::now();
        let mut renewed = None::<Instant>;
        let mut last = None::<Status>;
        let mut errors = 0;
        loop {
            match self.status() {
                Ok(status) => {
                    errors = 0;
                    if status.outcome() != Outcome::Pending {
                        self.withdraw();
                        return Ok(status);
                    }
                    if last.as_ref() != Some(&status) {
                        progress(&status);
                    }
                    last = Some(status);
                }
                Err(e) => {
                    errors += 1;
                    if errors >= MAX_ERRORS {
                        self.withdraw();
                        return Err(e);
                    }
                }
            }
            if renewed.is_none_or(|t| t.elapsed() >= RENEW) {
                self.request(None)?;
                renewed = Some(Instant::now());
            }
            let left = timeout.map(|t| t.saturating_sub(start.elapsed()));
            if let Some(status) = last.as_ref().filter(|_| cancelled() || left == Some(Duration::ZERO)) {
                return Ok(status.clone());
            }
            std::thread::sleep(left.map_or(POLL, |l| l.min(POLL)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempRepo;

    fn repo() -> (TempRepo, Review) {
        let repo = TempRepo::new();
        repo.write("a.txt", "a\n");
        repo.write("b.txt", "b\n");
        repo.commit_all("init");
        repo.write("a.txt", "a2\n");
        repo.write("b.txt", "b2\n");
        let review = Review::of(repo.path()).unwrap();
        (repo, review)
    }

    /// What pressing `Space` on each file does.
    fn mark(review: &Review, paths: &[&str]) {
        let mut reviews = Reviews::load(Some(review.git_dir.clone()));
        for f in git::snapshot(&review.root).unwrap().files.iter().filter(|f| paths.contains(&f.path.as_str())) {
            reviews.set(f, true);
        }
    }

    /// What ending the review does when there are no comments.
    fn approve(review: &Review) {
        window(review).approve(&git::snapshot(&review.root).unwrap().files).unwrap();
    }

    fn window(review: &Review) -> Handoff {
        Handoff::load(Some(review.git_dir.clone()))
    }

    fn on_file(path: &str, text: &str) -> Comment {
        Comment { path: path.into(), text: text.into(), lines: None }
    }

    #[test]
    fn approved_only_for_the_reviewed_content() {
        let (repo, review) = repo();
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
        mark(&review, &["a.txt"]);
        assert_eq!(review.status().unwrap().pending, ["b.txt"]);
        mark(&review, &["b.txt"]);
        let status = review.status().unwrap();
        assert_eq!(status.outcome(), Outcome::Pending, "the user has not ended the review");
        assert!(status.message().contains("has not ended the review"));
        approve(&review);
        assert_eq!(review.status().unwrap().outcome(), Outcome::Approved);

        // Any later edit needs a new review, and to end it again; so does a new file.
        repo.write("a.txt", "a3\n");
        assert_eq!(review.status().unwrap().pending, ["a.txt"]);
        mark(&review, &["a.txt"]);
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
        approve(&review);
        assert_eq!(review.status().unwrap().outcome(), Outcome::Approved);
        // A comment afterwards takes the approval back, even if it is deleted.
        let mut w = window(&review);
        w.set_draft(on_file("a.txt", "wait")).unwrap();
        w.set_draft(on_file("a.txt", "")).unwrap();
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
        repo.write("c.txt", "c\n");
        assert_eq!(review.status().unwrap().pending, ["c.txt"]);

        repo.commit_all("all");
        assert_eq!(review.status().unwrap().outcome(), Outcome::NothingToReview);
    }

    #[test]
    fn comments_reach_the_agent_once() {
        let (_repo, review) = repo();
        let mut w = window(&review);
        w.set_draft(on_file("a.txt", " rename this ")).unwrap();
        mark(&review, &["a.txt", "b.txt"]);
        // Everything is reviewed, but the user has not ended the review.
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
        assert_eq!(window(&review).drafts, [on_file("a.txt", "rename this")], "drafts survive a restart");

        w.send().unwrap();
        let status = review.status().unwrap();
        assert_eq!(status.outcome(), Outcome::ChangesRequested);
        assert!(status.message().contains("## a.txt\nrename this"));

        // One more sent while the first is being delivered is not lost.
        w.set_draft(on_file("b.txt", "and this")).unwrap();
        w.send().unwrap();
        review.delivered(&status);
        let next = review.status().unwrap();
        assert_eq!(next.feedback, [on_file("b.txt", "and this")]);
        review.delivered(&next);
        w.poll();
        assert_eq!(w.undelivered, 0);
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending, "comments are no approval");
    }

    #[test]
    fn empty_draft_is_removed() {
        let (_repo, review) = repo();
        let mut w = window(&review);
        w.set_draft(on_file("a.txt", "x")).unwrap();
        w.set_draft(on_file("a.txt", "  ")).unwrap();
        assert!(w.drafts.is_empty());
        assert_eq!(review.status().unwrap().drafts, 0);
    }

    #[test]
    fn waiting_shows_in_the_window_until_it_ends() {
        let (_repo, review) = repo();
        review.request(Some("Did things")).unwrap();
        let status = review.wait(Some(Duration::ZERO), || false, |_| {}).unwrap();
        assert_eq!(status.outcome(), Outcome::Pending);
        // It timed out, but the agent may ask again: the request and its summary stay.
        let mut w = window(&review);
        assert_eq!(w.request.as_deref(), Some("Did things"));

        let seen = std::cell::RefCell::new(Vec::new());
        let status = review
            .wait(None, || false, |s| {
                seen.borrow_mut().push(s.reviewed());
                match s.reviewed() {
                    0 => mark(&review, &["a.txt"]),
                    1 => mark(&review, &["b.txt"]),
                    _ => approve(&review),
                }
            })
            .unwrap();
        assert_eq!(status.outcome(), Outcome::Approved);
        assert_eq!(*seen.borrow(), [0, 1, 2]);
        w.poll();
        assert_eq!(w.request, None);
    }

    #[test]
    fn old_requests_are_ignored() {
        let (_repo, review) = repo();
        review.request(Some("gone")).unwrap();
        let file = std::fs::File::options().write(true).open(review.file("request.json")).unwrap();
        file.set_modified(std::time::SystemTime::now() - REQUEST_TTL * 2).unwrap();
        assert_eq!(window(&review).request, None);
    }

    #[test]
    fn several_comments_per_file_and_a_general_one() {
        let (_repo, review) = repo();
        let mut w = window(&review);
        let on_lines = |old, start, end, code: &str, text: &str| Comment {
            lines: Some(Lines { old, start, end, code: code.into() }),
            ..on_file("a.txt", text)
        };
        w.set_draft(on_lines(false, 3, 4, "x\ny", "two lines")).unwrap();
        w.set_draft(on_lines(true, 3, 3, "gone", "why")).unwrap();
        w.set_draft(on_file("a.txt", "the file")).unwrap();
        w.set_draft(on_file("", "add tests")).unwrap();
        w.set_draft(on_lines(true, 3, 3, "gone", "why?")).unwrap();
        assert_eq!(w.drafts.len(), 4, "the last one replaces the one on the same line");
        assert_eq!(window(&review).drafts, w.drafts, "drafts survive a restart");

        w.send().unwrap();
        let message = review.status().unwrap().message();
        for part in [
            "## The whole change\nadd tests\n",
            "## a.txt\nthe file\n",
            "## a.txt, lines 3-4\n> x\n> y\n\ntwo lines\n",
            "## a.txt, deleted line 3\n> gone\n\nwhy?\n",
        ] {
            assert!(message.contains(part), "{part:?} not in:\n{message}");
        }
        assert!(message.find("whole change") < message.find("the file"));
    }
}
