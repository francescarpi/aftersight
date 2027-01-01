//! State of one window (one repository) and the logic that is independent of drawing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::diff::{self, EXPAND_STEP, Expand, Fold, Layout, Row};
use crate::git::{self, FileEntry, Scope, Snapshot, Stats};
use crate::fonts::Fonts;
use crate::handoff::{Comment, Handoff, Lines};
use crate::review::Reviews;
use crate::settings::Settings;
use crate::theme;
use crate::ui;
use crate::update::Updates;
use crate::worker::{DiffKey, Event, LoadedDiff, Waker, Worker};

/// How often the working tree is re-read.
pub const REFRESH_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Unified,
    Split,
}

impl ViewMode {
    /// Name used in the settings saved between runs.
    pub fn key(self) -> &'static str {
        match self {
            ViewMode::Unified => "unified",
            ViewMode::Split => "split",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [ViewMode::Unified, ViewMode::Split].into_iter().find(|m| m.key() == key)
    }
}

/// How the two versions of a picture are compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageMode {
    SideBySide,
    Slider,
}

/// Parsed diffs kept in memory; beyond this many the cache is emptied.
const CACHE_LIMIT: usize = 200;
/// The same for the pictures in them, in bytes.
const CACHE_IMAGES: usize = 256 * 1024 * 1024;
/// How many files before/after the selection are loaded in advance.
const PREFETCH_AROUND: usize = 2;

/// Scroll position of the diff, as reported by the last frame.
#[derive(Default, Clone, Copy)]
pub struct ScrollInfo {
    pub offset: f32,
    pub viewport_h: f32,
    pub content_h: f32,
    /// Horizontal scroll and how far it can go.
    pub offset_x: f32,
    pub max_x: f32,
}

/// What all windows share: the settings (the theme and sizes are process-wide), the fonts
/// and the app's updates.
pub struct Shared {
    pub settings: Settings,
    pub fonts: Fonts,
    pub updates: Updates,
}

/// One window: a repository (or none yet) with its own selection, scroll and background threads.
pub struct App {
    pub repo: Option<PathBuf>,
    pub snapshot: Option<Snapshot>,
    pub scope: Scope,
    pub view: ViewMode,
    pub image_mode: ImageMode,
    /// Where the slider between two pictures is, from 0 to 1.
    pub image_split: f32,
    /// The pictures drawn last (the window only).
    pub textures: Option<ui::image_view::Textures>,
    /// The whole sidebar, or only the narrow strip with the progress.
    pub sidebar_open: bool,
    pub filter: String,
    pub selected: Option<String>,
    /// When the current selection was made (to delay the "loading" message).
    pub selected_at: Instant,
    /// Diff of the selected file, once it has been loaded.
    pub loaded: Option<Arc<LoadedDiff>>,
    pub error: Option<String>,
    pub last_refresh: Instant,
    status_in_flight: bool,
    pub collapsed_dirs: std::collections::HashSet<String>,
    pub reviews: Reviews,
    /// The agent waiting for this review, if any, and the comments for it.
    pub handoff: Handoff,
    /// The comment being written (its panel is open).
    pub comment: Option<ui::handoff::CommentEditor>,
    /// Lines being picked for a comment by dragging over their numbers.
    pub line_drag: Option<ui::diff_view::LineDrag>,

    pub scroll: ScrollInfo,
    /// The row of the diff under the mouse, if any.
    pub hovered_row: Option<usize>,
    /// Scroll to this offset on the next frame.
    pub pending_scroll: Option<f32>,
    /// Horizontal scroll offset to apply on the next frame (`h` / `l`).
    pub pending_hscroll: Option<f32>,
    pub focus_filter: bool,
    /// Something had the keyboard at the end of the last frame: egui takes it away on `Esc`
    /// before the keys are handled.
    had_focus: bool,

    worker: Worker,
    cache: HashMap<DiffKey, Arc<LoadedDiff>>,
    /// Scroll offset per diff, restored when coming back to a file.
    scroll_memory: HashMap<DiffKey, f32>,
    /// Expanded folds per diff (one entry per fold: `hunks + 1`).
    folds: HashMap<DiffKey, Vec<Fold>>,
    /// Rows of the selected diff in the current view, with its folds expanded.
    pub layout: Arc<Layout>,
    /// What `layout` was built from: diff, view, folds.
    layout_for: Option<(usize, bool, Vec<Fold>)>,
    /// Show the folder dialog on the first frame.
    pub pick_on_start: bool,
    pub settings_open: bool,
    pub settings_ui: ui::settings::SettingsUi,
    /// Folder dialog in progress: its answer arrives here (`None` = cancelled).
    folder_pick: Option<mpsc::Receiver<Option<PathBuf>>>,
    /// A folder chosen while this window already shows a repository: it opens in a new window.
    pub open_elsewhere: Vec<PathBuf>,
    /// Repositories opened in this window since the last frame (for the recent list).
    pub opened: Vec<PathBuf>,
    /// The user ended the review, and the agent has it or finds it when it asks: the window closes.
    pub finished: bool,
    /// Wakes up the frontend when a background thread has something for it.
    wake: Waker,
}

impl App {
    pub fn new(ctx: &egui::Context, view: ViewMode, sidebar_open: bool) -> Self {
        let ctx = ctx.clone();
        Self::with_waker(Arc::new(move || ctx.request_repaint()), view, sidebar_open)
    }

    /// An `App` for any frontend: `wake` is called when a background thread has news.
    pub fn with_waker(wake: Waker, view: ViewMode, sidebar_open: bool) -> Self {
        App {
            repo: None,
            snapshot: None,
            scope: Scope::All,
            view,
            image_mode: ImageMode::SideBySide,
            image_split: 0.5,
            textures: None,
            sidebar_open,
            filter: String::new(),
            selected: None,
            selected_at: Instant::now(),
            loaded: None,
            error: None,
            last_refresh: Instant::now(),
            status_in_flight: false,
            collapsed_dirs: Default::default(),
            reviews: Reviews::default(),
            handoff: Handoff::default(),
            comment: None,
            line_drag: None,
            scroll: ScrollInfo::default(),
            hovered_row: None,
            pending_scroll: None,
            pending_hscroll: None,
            focus_filter: false,
            had_focus: false,
            worker: Worker::spawn(wake.clone()),
            cache: HashMap::new(),
            scroll_memory: HashMap::new(),
            folds: HashMap::new(),
            layout: Arc::default(),
            layout_for: None,
            pick_on_start: false,
            settings_open: false,
            settings_ui: Default::default(),
            folder_pick: None,
            open_elsewhere: Vec::new(),
            opened: Vec::new(),
            finished: false,
            wake,
        }
    }

    // ---------- repository ----------

    pub fn open(&mut self, path: &Path) {
        self.snapshot = None;
        self.selected = None;
        self.loaded = None;
        self.filter.clear();
        self.collapsed_dirs.clear();
        self.cache.clear();
        self.scroll_memory.clear();
        self.status_in_flight = false;
        self.finished = false;
        match git::repo_root(path) {
            Ok(root) => {
                let git_dir = git::git_dir(&root).ok();
                self.reviews = Reviews::load(git_dir.clone());
                self.handoff = Handoff::load(git_dir);
                self.comment = None;
                self.opened.push(root.clone());
                self.repo = Some(root);
                self.error = None;
                self.refresh();
            }
            Err(e) => {
                self.repo = None;
                self.error = Some(format!("{} is not a git repository: {e}", path.display()));
            }
        }
    }

    /// Show the folder dialog without blocking the event loop.
    ///
    /// The blocking `rfd::FileDialog` runs a nested modal loop inside the winit
    /// event handler; quitting while it is open makes winit abort ("tried to handle
    /// event while another event is currently being handled"). The async dialog is
    /// a sheet on macOS: we only wait for its answer on a helper thread.
    pub fn pick_folder(&mut self) {
        if self.folder_pick.is_some() {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new().pick_folder();
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let path = pollster::block_on(dialog).map(|f| f.path().to_owned());
            let _ = tx.send(path);
            wake();
        });
        self.folder_pick = Some(rx);
    }

    fn poll_folder_pick(&mut self) {
        let Some(rx) = &self.folder_pick else { return };
        match rx.try_recv() {
            Ok(path) => {
                self.folder_pick = None;
                match path {
                    // This window already shows a repository: the new one gets its own.
                    Some(path) if self.repo.is_some() => self.open_elsewhere.push(path),
                    Some(path) => self.open(&path),
                    None => {}
                }
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => self.folder_pick = None,
        }
    }

    /// Ask the background thread to re-read the repository.
    pub fn refresh(&mut self) {
        let Some(root) = self.repo.clone() else { return };
        self.status_in_flight = true;
        self.worker.request_snapshot(root);
    }

    /// Apply whatever the background threads have finished.
    fn poll_worker(&mut self) {
        while let Some(event) = self.worker.try_recv() {
            match event {
                Event::Snapshot { root, result } => {
                    if self.repo.as_ref() != Some(&root) {
                        continue;
                    }
                    self.status_in_flight = false;
                    self.last_refresh = Instant::now();
                    match result {
                        Ok(snap) => {
                            self.reviews.sync(&snap.files);
                            self.handoff.poll();
                            if self.snapshot.as_ref() != Some(&snap) {
                                self.snapshot = Some(snap);
                            }
                            self.error = None;
                        }
                        Err(e) => self.error = Some(e),
                    }
                    self.ensure_selection();
                    // Re-check the diff on screen too: its content may change
                    // without the line counts changing.
                    self.show_selected();
                }
                Event::Diff { root, key, result } => {
                    if self.repo.as_ref() != Some(&root) {
                        continue;
                    }
                    let current = self.current_key().as_ref() == Some(&key);
                    match result {
                        Ok(loaded) => {
                            let memory = |l: &Arc<LoadedDiff>| l.images.as_ref().map_or(0, |i| i.memory());
                            let images = memory(&loaded);
                            let full = images > 0 && self.cache.values().map(memory).sum::<usize>() + images > CACHE_IMAGES;
                            if full || self.cache.len() >= CACHE_LIMIT {
                                self.cache.clear();
                            }
                            self.follow_lines(&loaded);
                            self.cache.insert(key, loaded.clone());
                            if current {
                                self.loaded = Some(loaded);
                                self.prefetch_neighbours();
                            }
                        }
                        Err(e) if current => self.error = Some(e),
                        Err(_) => {}
                    }
                }
            }
        }
    }

    // ---------- file list ----------

    /// Files visible in the sidebar (scope + filter), in display order: files still
    /// to review first, then reviewed ones; within each, folders first
    /// (alphabetically), then files at the root.
    pub fn visible_files(&self) -> Vec<&FileEntry> {
        let Some(snap) = &self.snapshot else { return Vec::new() };
        let needle = self.filter.to_lowercase();
        let mut files: Vec<&FileEntry> = snap
            .files
            .iter()
            .filter(|f| f.in_scope(self.scope))
            .filter(|f| needle.is_empty() || f.path.to_lowercase().contains(&needle))
            .collect();
        let key = |f: &FileEntry| (self.reviews.is_reviewed(f), f.dir().is_empty(), f.dir().to_owned(), f.file_name().to_owned());
        files.sort_by_cached_key(|f| key(f));
        files
    }

    pub fn scope_count(&self, scope: Scope) -> usize {
        self.snapshot
            .as_ref()
            .map_or(0, |s| s.files.iter().filter(|f| f.in_scope(scope)).count())
    }

    /// Total lines added/removed in the current scope.
    pub fn scope_totals(&self) -> (usize, Stats) {
        let Some(snap) = &self.snapshot else { return (0, Stats::default()) };
        let mut total = Stats::default();
        let mut n = 0;
        for f in snap.files.iter().filter(|f| f.in_scope(self.scope)) {
            n += 1;
            if let Some(s) = f.stats(self.scope) {
                total.added += s.added;
                total.deleted += s.deleted;
            }
        }
        (n, total)
    }

    /// (reviewed, total) among the files of the current scope.
    pub fn review_progress(&self) -> (usize, usize) {
        let Some(snap) = &self.snapshot else { return (0, 0) };
        let files: Vec<&FileEntry> = snap.files.iter().filter(|f| f.in_scope(self.scope)).collect();
        (files.iter().filter(|f| self.reviews.is_reviewed(f)).count(), files.len())
    }

    /// Mark or unmark a file as reviewed. Marking the selected file moves the
    /// selection to the next file still to review.
    pub fn toggle_reviewed(&mut self, path: &str) {
        let Some(file) = self.snapshot.as_ref().and_then(|s| s.files.iter().find(|f| f.path == path)).cloned() else {
            return;
        };
        let reviewed = !self.reviews.is_reviewed(&file);
        let next = if reviewed && self.selected.as_deref() == Some(path) {
            let pending: Vec<String> = self
                .visible_files()
                .into_iter()
                .filter(|f| !self.reviews.is_reviewed(f))
                .map(|f| f.path.clone())
                .collect();
            pending.iter().position(|p| p == path).and_then(|i| {
                pending.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| pending.get(j))).cloned()
            })
        } else {
            None
        };
        self.reviews.set(&file, reviewed);
        if !reviewed && let Err(e) = self.handoff.reopen() {
            self.error = Some(e);
        }
        if let Some(next) = next {
            self.select(next);
        }
    }

    /// Mark every file in the list as reviewed: the ones of the scope that the filter leaves, so
    /// none that is out of sight. The selection stays.
    pub fn mark_all_reviewed(&mut self) {
        let pending: Vec<FileEntry> =
            self.visible_files().into_iter().filter(|f| !self.reviews.is_reviewed(f)).cloned().collect();
        if !pending.is_empty() {
            self.reviews.mark_all(&pending);
        }
    }

    /// Every changed file (in any scope) is reviewed.
    pub fn all_reviewed(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| !s.files.is_empty() && s.files.iter().all(|f| self.reviews.is_reviewed(f)))
    }

    /// Open the panel to write a comment, or to edit the draft already on the same place.
    pub fn edit_comment(&mut self, on: Comment) {
        let comment = self.handoff.draft(&on).cloned().unwrap_or(on);
        self.comment = Some(ui::handoff::CommentEditor::new(comment));
    }

    /// Comment on the selected file.
    pub fn comment_file(&mut self) {
        if let Some(path) = self.selected_file().map(|f| f.path.clone()) {
            self.edit_comment(Comment { path, ..Default::default() });
        }
    }

    /// Comment on lines `start..=end` of one side of the diff on screen. A single line where
    /// a draft ends opens that draft.
    pub fn comment_lines(&mut self, old: bool, start: u32, end: u32) {
        let Some(loaded) = &self.loaded else { return };
        let path = loaded.key.path.clone();
        let code = loaded.diff.side_text(old, start, end);
        let ends_here = |c: &&Comment| {
            c.path == path && c.lines.as_ref().is_some_and(|l| l.end == end && l.covers(old, end, &code))
        };
        let there = (start == end).then(|| self.handoff.drafts.iter().find(ends_here).cloned()).flatten();
        self.edit_comment(there.unwrap_or(Comment {
            path,
            lines: Some(Lines { old, start, end, code }),
            ..Default::default()
        }));
    }

    /// Edit a draft from the list, with its file on screen.
    pub fn open_draft(&mut self, draft: Comment) {
        if self.visible_files().iter().any(|f| f.path == draft.path) {
            self.select(draft.path.clone());
        }
        self.edit_comment(draft);
    }

    pub fn save_comment(&mut self, comment: Comment) {
        if let Err(e) = self.handoff.set_draft(comment) {
            self.error = Some(e);
        }
    }

    /// Keep comments on the lines they were written for when a file changes. Only the All
    /// scope has the line numbers the agent sees.
    fn follow_lines(&mut self, loaded: &LoadedDiff) {
        let partial = diff::has_both_sides(&loaded.diff) && loaded.diff.source.is_empty();
        if loaded.key.scope != Scope::All || partial {
            return;
        }
        if let Err(e) = self.handoff.follow(&loaded.key.path, &loaded.diff) {
            self.error = Some(e);
        }
        if let Some(editor) = &mut self.comment
            && editor.comment.path == loaded.key.path
            && let Some(lines) = &mut editor.comment.lines
        {
            lines.follow(&loaded.diff);
        }
    }

    /// There is something to tell the agent: comments, or that every file is reviewed.
    pub fn can_end_review(&self) -> bool {
        !self.handoff.drafts.is_empty() || (self.all_reviewed() && self.handoff.undelivered == 0)
    }

    /// "Close and notify agent": the agent gets the comments, whether or not every file is
    /// reviewed, or the approval if there are none, and the window closes. It does not need the
    /// agent to be waiting right now: otherwise it finds the result when it asks again.
    pub fn end_review(&mut self) {
        if self.finished || !self.can_end_review() {
            return;
        }
        let told = if self.handoff.drafts.is_empty() {
            self.handoff.approve(self.snapshot.as_ref().map_or(&[], |s| &s.files))
        } else {
            self.send_comments()
        };
        match told {
            Ok(()) => self.finished = true,
            Err(e) => self.error = Some(e),
        }
        (self.wake)();
    }

    /// The user closes the window or quits the terminal some other way: with an agent waiting it
    /// is the same as ending the review, so it is not left waiting for one that is not coming.
    /// The comment being written is kept, and goes with the rest.
    pub fn leave(&mut self) {
        if let Some(editor) = self.comment.take() {
            self.save_comment(editor.comment);
        }
        self.handoff.poll();
        if self.handoff.request.is_some() {
            self.end_review();
        }
    }

    /// `Esc` with nothing open: with comments, the same as "Close and notify agent"; without
    /// them, the window just closes, like any other way of closing it.
    fn close(&mut self) {
        if !self.handoff.drafts.is_empty() {
            return self.end_review();
        }
        self.leave();
        self.finished = true;
        (self.wake)();
    }

    /// Give the drafts to the agent. Their files go back to pending: they count as reviewed
    /// again once the user has seen what the agent did.
    fn send_comments(&mut self) -> Result<(), String> {
        let files = self.snapshot.iter().flat_map(|s| &s.files);
        for f in files.filter(|f| self.handoff.drafts.iter().any(|c| c.path == f.path)) {
            if self.reviews.is_reviewed(f) {
                self.reviews.set(f, false);
            }
        }
        self.handoff.send()
    }

    pub fn selected_file(&self) -> Option<&FileEntry> {
        let sel = self.selected.as_ref()?;
        self.snapshot.as_ref()?.files.iter().find(|f| &f.path == sel && f.in_scope(self.scope))
    }

    /// Keep the selection valid: if the selected file is gone, pick the first visible one.
    fn ensure_selection(&mut self) {
        let visible = self.visible_files();
        let still_there = self.selected.as_ref().is_some_and(|s| visible.iter().any(|f| &f.path == s));
        if !still_there {
            self.selected = visible.first().map(|f| f.path.clone());
        }
    }

    pub fn select(&mut self, path: String) {
        if self.selected.as_ref() != Some(&path) {
            self.selected = Some(path);
            self.show_selected();
        }
    }

    pub fn set_scope(&mut self, scope: Scope) {
        if self.scope != scope {
            self.scope = scope;
            self.ensure_selection();
            self.show_selected();
        }
    }

    pub fn filter_changed(&mut self) {
        self.ensure_selection();
        self.show_selected();
    }

    /// Move the selection by `delta` within the visible files.
    pub fn move_selection(&mut self, delta: isize) {
        let visible = self.visible_files();
        if visible.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|s| visible.iter().position(|f| &f.path == s));
        let next = match current {
            Some(i) => (i as isize + delta).clamp(0, visible.len() as isize - 1) as usize,
            None => 0,
        };
        let path = visible[next].path.clone();
        self.select(path);
    }

    // ---------- diff ----------

    fn current_key(&self) -> Option<DiffKey> {
        self.selected.as_ref().map(|p| DiffKey { path: p.clone(), scope: self.scope })
    }

    /// Show the selected file's diff: instantly from the cache if we have it, and
    /// ask the background thread to (re)load it either way.
    fn show_selected(&mut self) {
        let key = self.current_key();
        let previous = self.loaded.as_ref().map(|l| l.key.clone());
        if key != previous {
            // Remember where we were in the old file, and go back to where we
            // were in the new one.
            if let Some(prev) = previous {
                self.scroll_memory.insert(prev, self.scroll.offset);
            }
            self.pending_scroll = Some(key.as_ref().and_then(|k| self.scroll_memory.get(k)).copied().unwrap_or(0.0));
            self.selected_at = Instant::now();
            self.loaded = key.as_ref().and_then(|k| self.cache.get(k)).cloned();
        }
        let (Some(root), Some(file)) = (self.repo.clone(), self.selected_file().cloned()) else {
            self.loaded = None;
            return;
        };
        // A diff highlighted with an older theme or code size is loaded again.
        let known = self.loaded.as_ref().filter(|l| l.style == theme::style_gen()).map(|l| l.raw_hash);
        self.worker.request_diff(root, file, self.scope, known, false);
    }

    /// Load the files around the selection in advance so ⌃N/⌃P feels instant.
    fn prefetch_neighbours(&mut self) {
        let Some(root) = self.repo.clone() else { return };
        let visible = self.visible_files();
        let Some(i) = self.selected.as_ref().and_then(|s| visible.iter().position(|f| &f.path == s)) else {
            return;
        };
        let lo = i.saturating_sub(PREFETCH_AROUND);
        let hi = (i + PREFETCH_AROUND).min(visible.len() - 1);
        let wanted: Vec<FileEntry> = (lo..=hi)
            .filter(|&j| j != i)
            .map(|j| visible[j])
            .filter(|f| {
                let key = DiffKey { path: f.path.clone(), scope: self.scope };
                self.cache.get(&key).is_none_or(|l| l.style != theme::style_gen())
            })
            .cloned()
            .collect();
        for file in wanted {
            self.worker.request_diff(root.clone(), file, self.scope, None, true);
        }
    }

    /// The file on screen is a picture with a before and an after.
    pub fn comparing_images(&self) -> bool {
        self.loaded.as_ref().and_then(|l| l.images.as_ref()).is_some_and(|i| i.both())
    }

    /// Rebuild `layout` if the diff, the view or the expanded folds changed.
    pub fn update_layout(&mut self) {
        let split = self.view == ViewMode::Split;
        let Some(loaded) = self.loaded.clone() else {
            self.layout = Arc::default();
            self.layout_for = None;
            return;
        };
        let folds = self.folds_of(&loaded);
        let key = (Arc::as_ptr(&loaded) as usize, split, folds);
        if self.layout_for.as_ref() != Some(&key) {
            self.layout = Arc::new(diff::layout(&loaded.diff, &key.2, split));
            self.layout_for = Some(key);
        }
    }

    /// The expanded folds of a diff (none if they were for a different set of hunks).
    fn folds_of(&self, loaded: &LoadedDiff) -> Vec<Fold> {
        let n = loaded.diff.hunks.len() + 1;
        self.folds.get(&loaded.key).filter(|f| f.len() == n).cloned().unwrap_or_default()
    }

    /// An expand button of fold `g` was clicked.
    pub fn expand_fold(&mut self, g: usize, how: Expand) {
        let Some(loaded) = self.loaded.clone() else { return };
        let Some(&hidden) = self.layout.hidden.get(g) else { return };
        let mut folds = self.folds_of(&loaded);
        folds.resize(loaded.diff.hunks.len() + 1, Fold::default());
        diff::expand(&mut folds[g], hidden, how);
        self.folds.insert(loaded.key.clone(), folds);
        self.update_layout();
    }

    /// Show more unchanged lines above or below the hunk that `row` belongs to, and scroll so
    /// that they are in sight. `row_h` is a row's height in the units of `scroll`.
    pub fn expand_around(&mut self, row: usize, below: bool, row_h: f32) {
        let Some(g) = diff::fold_near(&self.layout, row, below) else { return };
        let rows = &self.layout.rows;
        let before = rows.len();
        // Where the new lines go: under the header, or before the blank row over the next one.
        let Some(header) = rows.iter().position(|r| matches!(*r, Row::Hunk(h) | Row::Fold(h) if h == g)) else { return };
        let at = if below && rows[header] == Row::Hunk(g) { header.saturating_sub(1) } else { header };
        let how = match self.layout.hidden[g] {
            n if n <= EXPAND_STEP => Expand::All,
            _ if below => Expand::Down,
            _ => Expand::Up,
        };
        self.expand_fold(g, how);

        let added = self.layout.rows.len().saturating_sub(before);
        let top = at as f32 * row_h;
        let offset = self.pending_scroll.unwrap_or(self.scroll.offset);
        let to = if below {
            // The header after them too, if there is one.
            let end = (at + added + 2).min(self.layout.rows.len()) as f32 * row_h;
            offset.max((end - self.scroll.viewport_h).min(top))
        } else {
            offset.min(top)
        };
        if to != offset {
            self.pending_scroll = Some(to);
        }
    }

    /// The hunk the keys act on in the window, as one of its rows: the one under the mouse, or
    /// else the one in the middle of the view.
    fn row_in_focus(&self) -> usize {
        self.hovered_row.unwrap_or_else(|| {
            let offset = self.pending_scroll.unwrap_or(self.scroll.offset);
            ((offset + self.scroll.viewport_h / 2.0) / theme::row_h()) as usize
        })
    }

    /// The theme or code size changed: highlighted diffs must be loaded again.
    pub fn restyle(&mut self) {
        self.show_selected();
    }

    /// Scrolls the diff up or down by a few rows (`dir` is 1 or -1).
    fn scroll_vertically(&mut self, dir: f32) {
        let step = theme::row_h() * 3.0;
        let max = (self.scroll.content_h - self.scroll.viewport_h).max(0.0);
        let from = self.pending_scroll.unwrap_or(self.scroll.offset);
        self.pending_scroll = Some((from + dir * step).clamp(0.0, max));
    }

    /// Scrolls the diff sideways by about ten characters (`dir` is 1 or -1).
    fn scroll_horizontally(&mut self, dir: f32) {
        let step = theme::code_px() * 6.0;
        let from = self.pending_hscroll.unwrap_or(self.scroll.offset_x);
        self.pending_hscroll = Some((from + dir * step).clamp(0.0, self.scroll.max_x));
    }

    // ---------- per-frame ----------

    fn handle_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        let typing = ctx.egui_wants_keyboard_input();
        // `Esc` first leaves whatever has the keyboard, the mouse or a list open.
        let busy = typing || self.had_focus || egui::Popup::is_any_open(ctx);
        let mut actions = Vec::new();
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND, Key::R) {
                actions.push("refresh");
            }
            // On macOS ⌘O and ⌘, are menu shortcuts: the menu gets them, not egui.
            if i.consume_key(Modifiers::COMMAND, Key::O) {
                actions.push("open");
            }
            if i.consume_key(Modifiers::COMMAND, Key::P) {
                actions.push("filter");
            }
            if i.consume_key(Modifiers::COMMAND, Key::Comma) {
                actions.push("settings");
            }
            if i.consume_key(Modifiers::COMMAND, Key::S) {
                actions.push("toggle-sidebar");
            }
            if self.settings_open || self.comment.is_some() {
                return; // the open panel takes the keyboard
            }
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Enter) {
                actions.push("end-review");
            }
            if typing {
                if i.consume_key(Modifiers::NONE, Key::Escape) {
                    actions.push("unfocus");
                }
                return;
            }
            // Not when it repeats: holding it to close a panel must not close the window too.
            let esc = i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key: Key::Escape, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
            });
            if esc && !busy && !i.pointer.any_down() {
                actions.push("close");
            }
            if i.consume_key(Modifiers::CTRL, Key::N) {
                actions.push("next-file");
            }
            if i.consume_key(Modifiers::CTRL, Key::P) {
                actions.push("prev-file");
            }
            // Before the plain keys, which ignore Shift.
            if i.consume_key(Modifiers::SHIFT, Key::C) {
                actions.push("comment-all");
            }
            if i.consume_key(Modifiers::SHIFT, Key::A) {
                actions.push("all-reviewed");
            }
            if i.consume_key(Modifiers::SHIFT, Key::K) {
                actions.push("more-above");
            }
            if i.consume_key(Modifiers::SHIFT, Key::J) {
                actions.push("more-below");
            }
            for (key, action) in [
                (Key::J, "scroll-down"),
                (Key::ArrowDown, "scroll-down"),
                (Key::K, "scroll-up"),
                (Key::ArrowUp, "scroll-up"),
                (Key::N, "next-file"),
                (Key::P, "prev-file"),
                (Key::L, "scroll-right"),
                (Key::ArrowRight, "scroll-right"),
                (Key::H, "scroll-left"),
                (Key::ArrowLeft, "scroll-left"),
                (Key::V, "toggle-view"),
                (Key::Space, "toggle-reviewed"),
                (Key::C, "comment"),
            ] {
                if i.consume_key(Modifiers::NONE, key) {
                    actions.push(action);
                }
            }
        });
        for action in actions {
            match action {
                "refresh" => self.refresh(),
                "open" => self.pick_folder(),
                "filter" => {
                    self.sidebar_open = true;
                    self.focus_filter = true;
                }
                "toggle-sidebar" => self.sidebar_open = !self.sidebar_open,
                "settings" => self.settings_open = !self.settings_open,
                "unfocus" => ctx.memory_mut(|m| m.stop_text_input()),
                "next-file" => self.move_selection(1),
                "prev-file" => self.move_selection(-1),
                "scroll-down" => self.scroll_vertically(1.0),
                "scroll-up" => self.scroll_vertically(-1.0),
                "scroll-right" => self.scroll_horizontally(1.0),
                "scroll-left" => self.scroll_horizontally(-1.0),
                "toggle-reviewed" => {
                    if let Some(path) = self.selected.clone() {
                        self.toggle_reviewed(&path);
                    }
                }
                "all-reviewed" => self.mark_all_reviewed(),
                "end-review" => self.end_review(),
                "close" => self.close(),
                "comment" => self.comment_file(),
                "comment-all" => self.edit_comment(Comment::default()),
                "more-above" => self.expand_around(self.row_in_focus(), false, theme::row_h()),
                "more-below" => self.expand_around(self.row_in_focus(), true, theme::row_h()),
                "toggle-view" if self.comparing_images() => {
                    self.image_mode = match self.image_mode {
                        ImageMode::SideBySide => ImageMode::Slider,
                        ImageMode::Slider => ImageMode::SideBySide,
                    }
                }
                "toggle-view" => {
                    self.view = match self.view {
                        ViewMode::Unified => ViewMode::Split,
                        ViewMode::Split => ViewMode::Unified,
                    }
                }
                _ => {}
            }
        }
    }
}

impl App {
    /// Apply what the background threads finished and re-read the repository when it is time.
    /// The part of `tick` every frontend needs.
    pub fn poll(&mut self) {
        self.poll_worker();
        if self.repo.is_some() && !self.status_in_flight && self.last_refresh.elapsed() >= REFRESH_EVERY {
            self.refresh();
        }
    }

    /// What does not need drawing: watching the repository. Also runs while the window is hidden.
    pub fn tick(&mut self, ctx: &egui::Context) {
        self.poll();
        // Wake up for auto-refresh and the "updated N s ago" label.
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    /// One frame of this window: background results, auto-refresh, keys, drawing.
    pub fn frame(&mut self, ui: &mut egui::Ui, shared: &mut Shared) {
        if self.pick_on_start {
            self.pick_on_start = false;
            self.pick_folder();
        }
        self.poll_folder_pick();
        self.tick(ui.ctx());

        self.update_layout();
        self.handle_keys(ui.ctx());
        self.update_layout();
        ui::show(self, shared, ui);
        self.had_focus = ui.ctx().egui_wants_keyboard_input();
    }
}
