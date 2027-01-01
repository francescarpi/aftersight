//! The terminal version (`aftersight tui`): the same `App` as a window (repository, background
//! threads, selection, diff cache, review marks, comments for the agent), drawn with ratatui
//! instead of egui.
//!
//! In here the scroll offsets of `App` (`scroll`, `pending_scroll`, `pending_hscroll`) count
//! rows and characters, not points.

mod draw;
mod editor;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode,
    KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};

use crate::app::{App, ViewMode};
use crate::diff::{EXPAND_STEP, Expand, LineKind, Row};
use crate::git::Scope;
use crate::handoff::Comment;
use crate::shared;
use crate::theme;
use crate::update::{self, State, Target, Updates};
use crate::worker::DiffKey;
use editor::TextBox;

/// How often the screen is drawn again with nothing happening (the "updated N s ago" label,
/// the "Loading…" message).
const IDLE_REDRAW: Duration = Duration::from_millis(500);
/// Rows scrolled by the mouse wheel.
const WHEEL_ROWS: f32 = 3.0;
/// Characters scrolled sideways by `h` / `l`.
const HSCROLL_CHARS: f32 = 8.0;

enum Msg {
    Input(Event),
    /// A background thread has something.
    Wake,
}

/// What a row of the file list is, for clicks on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    None,
    File(String),
    /// A section or a folder, folded and unfolded with a click: its key in `App::collapsed_dirs`.
    Fold(String),
}

/// The terminal frontend's own state, around the shared `App`.
pub struct Tui {
    pub app: App,
    /// Where the last frame drew the file list and the diff (for the mouse).
    list_area: Rect,
    diff_area: Rect,
    /// Where the last frame drew "close and notify agent", to click it.
    end_area: Rect,
    /// First row of the file list on screen, and the file of each row drawn (for clicks).
    list_offset: usize,
    list_rows: Vec<ListRow>,
    /// The diff row the line cursor is on, and the diff it is in.
    cursor: usize,
    cursor_for: Option<DiffKey>,
    /// The cursor moved by the keyboard: the view follows it on the next frame.
    cursor_moved: bool,
    /// The other end of the lines picked for a comment (`V`, or a drag), if any.
    anchor: Option<usize>,
    /// Where a mouse drag over the diff started.
    drag_from: Option<usize>,
    /// The text of the comment being written (`app.comment`), and the width it wraps at.
    text: Option<TextBox>,
    text_width: usize,
    /// The list of comments (`L`) is open, with this one selected.
    list: Option<usize>,
    /// Typing in the file filter (`/`).
    filtering: bool,
    /// Side by side: lines are picked on the old (left) side, chosen by clicking that half.
    left: bool,
    /// Columns of the whole sidebar chosen by dragging its edge; `None` until then (automatic).
    sidebar_width: Option<u16>,
    /// Where the last frame drew the line between the sidebar and the diff, and whether it is
    /// being dragged.
    separator: Rect,
    resizing: bool,
    /// The key help (`?`) is open, scrolled this far.
    help: Option<usize>,
    /// The theme list (`t`) is open.
    themes: Option<ThemePicker>,
    /// Where the terminal's own choices are saved (the theme); `None` saves nothing (tests).
    prefs: Option<PathBuf>,
    /// New versions of what is running (`U` installs one), looked for if `check_updates`.
    pub updates: Updates,
    check_updates: bool,
    /// An update is in place: quit and start it.
    restart: bool,
    quit: bool,
}

/// The theme list: the one selected (shown while choosing) and the one to go back to.
pub struct ThemePicker {
    selected: usize,
    before: &'static str,
}

impl Tui {
    pub fn new(app: App) -> Self {
        Tui {
            app,
            list_area: Rect::default(),
            diff_area: Rect::default(),
            end_area: Rect::default(),
            list_offset: 0,
            list_rows: Vec::new(),
            cursor: 0,
            cursor_for: None,
            cursor_moved: false,
            anchor: None,
            drag_from: None,
            text: None,
            text_width: 60,
            list: None,
            filtering: false,
            left: false,
            sidebar_width: None,
            separator: Rect::default(),
            resizing: false,
            help: None,
            themes: None,
            prefs: None,
            updates: Updates::with(None, Arc::new(|| {})),
            check_updates: false,
            restart: false,
            quit: false,
        }
    }

    /// One key press.
    pub fn key(&mut self, key: KeyEvent) {
        if self.updates.state == State::Updated {
            self.updates.state = State::Idle;
        }
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.app.comment.is_some() {
            return self.editor_key(key);
        }
        if self.list.is_some() {
            return self.list_key(key);
        }
        if self.filtering {
            return self.filter_key(key);
        }
        if self.help.is_some() {
            return self.help_key(key);
        }
        if self.themes.is_some() {
            return self.theme_key(key);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let page = (self.app.scroll.viewport_h - 2.0).max(1.0);
        match key.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('r') if ctrl => self.app.refresh(),
            KeyCode::Char('n') => self.app.move_selection(1),
            KeyCode::Char('p') => self.app.move_selection(-1),
            KeyCode::Char('d') if ctrl => self.page(page / 2.0),
            KeyCode::Char('u') if ctrl => self.page(-page / 2.0),
            KeyCode::Char('f') if ctrl => self.page(page),
            KeyCode::Char('b') if ctrl => self.page(-page),
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-1),
            KeyCode::PageDown => self.page(page),
            KeyCode::PageUp => self.page(-page),
            KeyCode::Char('g') | KeyCode::Home => self.move_cursor(isize::MIN / 2),
            KeyCode::Char('G') | KeyCode::End => self.move_cursor(isize::MAX / 2),
            KeyCode::Char('l') | KeyCode::Right => self.hscroll_by(HSCROLL_CHARS),
            KeyCode::Char('h') | KeyCode::Left => self.hscroll_by(-HSCROLL_CHARS),
            KeyCode::Char(' ') => {
                if let Some(path) = self.app.selected.clone() {
                    self.app.toggle_reviewed(&path);
                }
            }
            KeyCode::Char('A') => self.app.mark_all_reviewed(),
            KeyCode::Char('V') => {
                self.left = false;
                self.anchor = if self.anchor.is_some() { None } else { Some(self.cursor) };
            }
            KeyCode::Esc if self.anchor.is_some() => self.anchor = None,
            KeyCode::Esc if !self.app.filter.is_empty() => {
                self.app.filter.clear();
                self.app.filter_changed();
            }
            // With comments, the same as `F`; without them, just quit.
            KeyCode::Esc if !self.app.handoff.drafts.is_empty() => self.app.end_review(),
            KeyCode::Esc => self.quit = true,
            KeyCode::Char('/') => {
                // The filter is in the whole sidebar.
                if !self.app.sidebar_open {
                    self.set_sidebar(true);
                }
                self.filtering = true;
            }
            KeyCode::Char('s') => self.set_sidebar(!self.app.sidebar_open),
            KeyCode::Char('?') => self.help = Some(0),
            KeyCode::Char('U') => self.update(),
            KeyCode::Char('t') => {
                let selected = theme::PALETTES.iter().position(|p| p.id == theme::pal().id).unwrap_or(0);
                self.themes = Some(ThemePicker { selected, before: theme::pal().id });
            }
            KeyCode::Char('v') => {
                self.app.view = match self.app.view {
                    ViewMode::Unified => ViewMode::Split,
                    ViewMode::Split => ViewMode::Unified,
                };
                self.share(shared::VIEW, self.app.view.key());
                self.keep_cursor_on_its_line();
            }
            KeyCode::Char('K') => self.expand_around(false),
            KeyCode::Char('J') => self.expand_around(true),
            KeyCode::Char('e') => self.expand(false),
            KeyCode::Char('E') => self.expand(true),
            KeyCode::Char('c') => match self.picked_lines() {
                Some((old, start, end)) => {
                    self.app.comment_lines(old, start, end);
                    self.anchor = None;
                }
                None => self.app.comment_file(),
            },
            KeyCode::Char('C') => self.app.edit_comment(Comment::default()),
            KeyCode::Char('F') => self.app.end_review(),
            KeyCode::Char('L') if !self.app.handoff.drafts.is_empty() => self.list = Some(0),
            KeyCode::Char('1') => self.app.set_scope(Scope::All),
            KeyCode::Char('2') => self.app.set_scope(Scope::Staged),
            KeyCode::Char('3') => self.app.set_scope(Scope::Unstaged),
            KeyCode::Tab => self.app.set_scope(next_scope(self.app.scope, 1)),
            KeyCode::BackTab => self.app.set_scope(next_scope(self.app.scope, -1)),
            _ => {}
        }
    }

    /// Keys while a comment is being written: they are text, except the ones that close it,
    /// which keep it as a draft (an empty one is removed).
    fn editor_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.close_editor(),
            KeyCode::Char('s' | 'c') if ctrl => self.close_editor(),
            _ => {
                let width = self.text_width;
                self.text.get_or_insert_with(|| TextBox::new(&self.app.comment.as_ref().unwrap().comment.text)).key(key, width);
            }
        }
    }

    fn close_editor(&mut self) {
        let Some(mut editor) = self.app.comment.take() else { return };
        if let Some(text) = self.text.take() {
            editor.comment.text = text.text();
        }
        self.app.save_comment(editor.comment);
    }

    /// Keys while typing in the file filter: text, except the ones that move between the files
    /// it leaves and the ones that close it (the filter stays).
    fn filter_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let before = self.app.filter.clone();
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.filtering = false,
            KeyCode::Char('c') if ctrl => self.filtering = false,
            KeyCode::Char('u') if ctrl => self.app.filter.clear(),
            KeyCode::Down => self.app.move_selection(1),
            KeyCode::Up => self.app.move_selection(-1),
            KeyCode::Backspace => drop(self.app.filter.pop()),
            KeyCode::Char(c) if !ctrl => self.app.filter.push(c),
            _ => {}
        }
        if self.app.filter != before {
            self.app.filter_changed();
        }
    }

    /// Show the unchanged lines of the fold whose header (or end bar) the cursor is on: 20 more,
    /// next to the hunk, or all of them. The cursor and the view stay with the header.
    fn expand(&mut self, all: bool) {
        let Some(loaded) = self.app.loaded.clone() else { return };
        let hunks = loaded.diff.hunks.len();
        let row = self.app.layout.rows.get(self.cursor).copied();
        let g = match row {
            Some(Row::Hunk(h)) => h,
            Some(Row::Fold(g)) => g,
            _ => return,
        };
        let hidden = self.app.layout.hidden.get(g).copied().unwrap_or(0);
        if hidden == 0 {
            return;
        }
        let how = if all || hidden <= EXPAND_STEP {
            Expand::All
        } else if g == hunks {
            Expand::Down
        } else {
            Expand::Up
        };
        self.app.expand_fold(g, how);
        if let Some(now) = row.and_then(|r| self.app.layout.rows.iter().position(|x| *x == r)) {
            let moved = now as f32 - self.cursor as f32;
            self.app.pending_scroll = Some((self.app.scroll.offset + moved).max(0.0));
            self.cursor = now;
        }
    }

    /// Show more unchanged lines above or below the hunk the cursor is in. The cursor (and the
    /// other end of the picked lines) stays on its line.
    fn expand_around(&mut self, below: bool) {
        let before = self.app.layout.clone();
        self.app.expand_around(self.cursor, below, 1.0);
        let rows = &self.app.layout.rows;
        let now = |i: usize| before.rows.get(i).and_then(|r| rows.iter().position(|x| x == r)).unwrap_or(i);
        self.cursor = now(self.cursor);
        self.anchor = self.anchor.map(now);
    }

    /// After a change of view, the cursor is on the row of the same line in the new rows.
    fn keep_cursor_on_its_line(&mut self) {
        let line = self.line_of(self.cursor);
        let before = self.cursor;
        self.app.update_layout();
        if let Some(line) = line {
            let rows = self.app.layout.rows.len();
            if let Some(now) = (0..rows).find(|&r| self.line_of(r) == Some(line) || self.other_side_of(r) == Some(line)) {
                self.cursor = now;
                self.app.pending_scroll = Some((self.app.scroll.offset + now as f32 - before as f32).max(0.0));
            }
        }
        self.anchor = None;
    }

    fn help_key(&mut self, key: KeyEvent) {
        let at = self.help.unwrap_or(0);
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.help = Some(at + 1),
            KeyCode::Char('k') | KeyCode::Up => self.help = Some(at.saturating_sub(1)),
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?' | 'q') => self.help = None,
            _ => {}
        }
    }

    /// The theme list: moving shows each theme at once; Enter keeps it, Esc goes back.
    fn theme_key(&mut self, key: KeyEvent) {
        let Some(picker) = &mut self.themes else { return };
        let last = theme::PALETTES.len() - 1;
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => picker.selected = (picker.selected + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => picker.selected = picker.selected.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => picker.selected = 0,
            KeyCode::Char('G') | KeyCode::End => picker.selected = last,
            KeyCode::Enter => {
                let id = theme::PALETTES[picker.selected].id;
                self.themes = None;
                self.save_pref("theme", id);
                return;
            }
            KeyCode::Esc | KeyCode::Char('q' | 't') => {
                let before = picker.before;
                self.themes = None;
                self.set_theme(before);
                return;
            }
            _ => return,
        }
        let id = theme::PALETTES[picker.selected].id;
        self.set_theme(id);
    }

    /// The next step of an update: download the new version, then put it in place (and restart).
    fn update(&mut self) {
        match self.updates.state.clone() {
            State::Available(_) => self.updates.download(),
            State::Ready(_) => self.updates.install(),
            State::Failed(_, Some(release)) => {
                self.updates.state = State::Available(release);
                self.updates.download();
            }
            State::Failed(_, None) | State::UpToDate | State::Idle => self.updates.check(true),
            _ => {}
        }
    }

    /// The whole sidebar, or the narrow strip with the progress and a mark per file.
    fn set_sidebar(&mut self, open: bool) {
        self.app.sidebar_open = open;
        self.list_offset = 0;
        self.share(shared::SIDEBAR_OPEN, if open { "true" } else { "false" });
    }

    /// Keep a choice shared with the window (`shared.rs`) for the next start of either.
    fn share(&mut self, key: &str, value: &str) {
        let Some(dir) = &self.prefs else { return };
        if let Err(e) = shared::set(dir, &[(key, value)]) {
            self.app.error = Some(format!("could not save {}: {e}", dir.join(shared::FILE).display()));
        }
    }

    /// Keep one of the terminal's own choices for the next start.
    fn save_pref(&mut self, key: &str, value: &str) {
        let Some(dir) = &self.prefs else { return };
        let file = dir.join(PREFS_FILE);
        let mut prefs = read_prefs(Some(dir));
        prefs[key] = value.into();
        let write = || std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&file, prefs.to_string()));
        if let Err(e) = write() {
            self.app.error = Some(format!("could not save {}: {e}", file.display()));
        }
    }

    /// Switch theme: highlighted diffs bake colors in, so they are loaded again.
    fn set_theme(&mut self, id: &str) {
        if theme::set_theme(id) {
            theme::bump_style();
            self.app.restyle();
        }
    }

    fn list_key(&mut self, key: KeyEvent) {
        let n = self.app.handoff.drafts.len();
        let Some(i) = self.list.filter(|&i| i < n) else {
            self.list = None;
            return;
        };
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.list = Some((i + 1).min(n - 1)),
            KeyCode::Char('k') | KeyCode::Up => self.list = Some(i.saturating_sub(1)),
            KeyCode::Enter => {
                self.list = None;
                let draft = self.app.handoff.drafts[i].clone();
                self.app.open_draft(draft);
            }
            KeyCode::Esc | KeyCode::Char('q' | 'L') => self.list = None,
            _ => {}
        }
    }

    /// Pasted text (only a comment being written takes it).
    pub fn paste(&mut self, text: &str) {
        if let (Some(_), Some(t)) = (&self.app.comment, &mut self.text) {
            t.paste(text);
        }
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        if self.app.comment.is_some() || self.list.is_some() || self.help.is_some() || self.themes.is_some() {
            return;
        }
        let at = Position::new(m.column, m.row);
        if m.kind == MouseEventKind::Down(MouseButton::Left) && self.end_area.contains(at) {
            return self.app.end_review();
        }
        // The edge of the whole sidebar: dragging it resizes the sidebar.
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) if self.app.sidebar_open && self.separator.contains(at) => {
                self.resizing = true;
                return;
            }
            MouseEventKind::Drag(MouseButton::Left) if self.resizing => {
                self.sidebar_width = Some(m.column.saturating_sub(self.list_area.x));
                return;
            }
            MouseEventKind::Up(_) if self.resizing => {
                self.resizing = false;
                if let Some(width) = self.sidebar_width {
                    self.save_pref("sidebar_width", &width.to_string());
                }
                return;
            }
            _ => {}
        }
        let over_diff = self.diff_area.contains(at);
        let diff_row = || self.app.scroll.offset as usize + (m.row - self.diff_area.y) as usize;
        match m.kind {
            MouseEventKind::ScrollDown if over_diff => self.scroll_by(WHEEL_ROWS),
            MouseEventKind::ScrollUp if over_diff => self.scroll_by(-WHEEL_ROWS),
            MouseEventKind::ScrollRight if over_diff => self.hscroll_by(WHEEL_ROWS),
            MouseEventKind::ScrollLeft if over_diff => self.hscroll_by(-WHEEL_ROWS),
            MouseEventKind::ScrollDown if self.list_area.contains(at) => self.app.move_selection(1),
            MouseEventKind::ScrollUp if self.list_area.contains(at) => self.app.move_selection(-1),
            MouseEventKind::Down(MouseButton::Left) if over_diff => {
                self.cursor = diff_row();
                self.anchor = None;
                self.drag_from = Some(self.cursor);
                self.left = self.app.view == ViewMode::Split && m.column < self.diff_area.x + self.diff_area.width / 2;
            }
            MouseEventKind::Drag(MouseButton::Left) if over_diff && self.drag_from.is_some() => {
                self.cursor = diff_row();
                self.anchor = self.drag_from;
            }
            MouseEventKind::Up(_) => self.drag_from = None,
            MouseEventKind::Down(MouseButton::Left) if self.list_area.contains(at) => {
                let row = (m.row - self.list_area.y) as usize;
                match self.list_rows.get(row).cloned() {
                    Some(ListRow::File(path)) => self.app.select(path),
                    Some(ListRow::Fold(key)) => fold(&mut self.app.collapsed_dirs, key),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn move_cursor(&mut self, rows: isize) {
        let (first, last) = cursor_range(&self.app.layout.rows);
        self.cursor = (self.cursor as isize).saturating_add(rows).clamp(first as isize, last as isize) as usize;
        self.cursor_moved = true;
    }

    /// Scroll by a page (or part of one), with the cursor.
    fn page(&mut self, rows: f32) {
        self.scroll_by(rows);
        self.move_cursor(rows as isize);
    }

    fn scroll_by(&mut self, rows: f32) {
        let from = self.app.pending_scroll.unwrap_or(self.app.scroll.offset);
        self.app.pending_scroll = Some((from + rows).max(0.0));
    }

    fn hscroll_by(&mut self, chars: f32) {
        let from = self.app.pending_hscroll.unwrap_or(self.app.scroll.offset_x);
        self.app.pending_hscroll = Some((from + chars).max(0.0));
    }

    /// The side and line of a diff row, for comments: deleted lines are on the old side, the
    /// rest on the new one (the numbers the agent sees). Side by side, a row has a line on
    /// each half: the right one, or the left one after a click on that half.
    fn line_of(&self, row: usize) -> Option<(bool, u32)> {
        self.sides(row, self.left)
    }

    /// The line on the half `line_of` does not choose, if there is one.
    fn other_side_of(&self, row: usize) -> Option<(bool, u32)> {
        self.sides(row, !self.left).filter(|l| Some(*l) != self.line_of(row))
    }

    fn sides(&self, row: usize, left: bool) -> Option<(bool, u32)> {
        let loaded = self.app.loaded.as_ref()?;
        let of = |at: (usize, usize)| {
            let line = loaded.diff.line(at);
            let old = line.kind == LineKind::Del;
            Some((old, if old { line.old_no } else { line.new_no }?))
        };
        match *self.app.layout.rows.get(row)? {
            Row::Line(h, l) => of((h, l)),
            Row::Source { new, .. } => Some((false, new)),
            Row::Pair(old, new) => {
                let (first, second) = if left { (old, new) } else { (new, old) };
                first.or(second).and_then(of)
            }
            _ => None,
        }
    }

    /// The lines picked for a comment: on the side of the first line, from the anchor to the
    /// cursor.
    fn picked_lines(&self) -> Option<(bool, u32, u32)> {
        let anchor = self.anchor?;
        let (a, b) = (anchor.min(self.cursor), anchor.max(self.cursor));
        let (old, _) = (a..=b).find_map(|r| self.line_of(r))?;
        let numbers: Vec<u32> = (a..=b).filter_map(|r| self.line_of(r)).filter(|l| l.0 == old).map(|l| l.1).collect();
        Some((old, *numbers.iter().min()?, *numbers.iter().max()?))
    }

    /// Apply the background threads' news and draw.
    pub fn draw(&mut self, frame: &mut ratatui::Frame) {
        self.app.poll();
        self.updates.tick(self.check_updates);
        // In place: start it, unless a comment is being written.
        if matches!(self.updates.state, State::Installed(_)) && self.text.is_none() {
            self.restart = true;
            self.quit = true;
        }
        self.app.update_layout();
        match &self.app.comment {
            Some(editor) if self.text.is_none() => self.text = Some(TextBox::new(&editor.comment.text)),
            None => self.text = None,
            _ => {}
        }
        draw::frame(self, frame);
        // The user ended the review: like the window, the terminal closes.
        if self.app.finished {
            self.quit = true;
        }
    }
}

/// Fold a section or folder of the file list, or unfold it.
fn fold(collapsed: &mut std::collections::HashSet<String>, key: String) {
    if !collapsed.remove(&key) {
        collapsed.insert(key);
    }
}

/// The rows the line cursor can be on: not the blank ones around the diff.
fn cursor_range(rows: &[Row]) -> (usize, usize) {
    let first = rows.iter().position(|r| *r != Row::Gap).unwrap_or(0);
    let last = rows.iter().rposition(|r| *r != Row::Gap).unwrap_or(0).max(first);
    (first, last)
}

fn next_scope(scope: Scope, dir: isize) -> Scope {
    const ALL: [Scope; 3] = [Scope::All, Scope::Staged, Scope::Unstaged];
    let i = ALL.iter().position(|&s| s == scope).unwrap_or(0) as isize;
    ALL[(i + dir).rem_euclid(ALL.len() as isize) as usize]
}

/// The terminal's own choices (the theme), next to eframe's storage: a JSON map of strings.
const PREFS_FILE: &str = "tui.json";

fn read_json(file: PathBuf) -> serde_json::Value {
    let read = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok());
    read.filter(serde_json::Value::is_object).unwrap_or_else(|| serde_json::json!({}))
}

fn read_prefs(dir: Option<&Path>) -> serde_json::Value {
    dir.map_or_else(|| serde_json::json!({}), |dir| read_json(dir.join(PREFS_FILE)))
}

/// What the terminal starts with, besides the theme (which is applied).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Start {
    view: ViewMode,
    sidebar_open: bool,
    /// The terminal's own: the columns of the whole sidebar, if they were chosen.
    sidebar_width: Option<u16>,
    /// The app's setting: look for new versions by itself.
    check_updates: bool,
}

/// The theme: the terminal's own choice, or else the app's. The diff view and the sidebar: the
/// ones shared with the window (`shared.rs`), or else, as kept by older versions, the
/// terminal's or the app's. The app's are read from eframe's storage (also a JSON map of
/// strings), never written there: the app writes that file whole.
fn load_settings(dir: Option<&Path>) -> Start {
    let app = dir.map_or_else(|| serde_json::json!({}), |dir| read_json(dir.join("app.ron")));
    let shared = dir.map_or_else(|| serde_json::json!({}), |dir| read_json(dir.join(shared::FILE)));
    let own = read_prefs(dir);
    let pick = |key: &str| [&shared, &own, &app].into_iter().filter_map(|v| v.get(key)?.as_str()).map(str::to_owned).collect::<Vec<_>>();
    if let Some(id) = pick("theme").iter().find(|id| theme::PALETTES.iter().any(|p| p.id == id.as_str())) {
        theme::set_theme(id);
    }
    Start {
        view: pick("view").iter().find_map(|v| ViewMode::from_key(v)).unwrap_or(ViewMode::Unified),
        sidebar_open: pick("sidebar_open").first().is_none_or(|v| v != "false"),
        sidebar_width: own.get("sidebar_width").and_then(|v| v.as_str()?.parse().ok()),
        check_updates: pick("check_updates").first().is_none_or(|v| v != "false"),
    }
}

/// Run the terminal version on the repository at `path` until the user quits.
pub fn run(path: &Path) -> Result<(), String> {
    let prefs = eframe::storage_dir("aftersight");
    let start = load_settings(prefs.as_deref());
    let (tx, rx) = mpsc::channel();
    let wake = tx.clone();
    let mut app = App::with_waker(Arc::new(move || drop(wake.send(Msg::Wake))), start.view, start.sidebar_open);
    app.open(path);
    if app.repo.is_none() {
        return Err(app.error.unwrap_or_else(|| format!("cannot open {}", path.display())));
    }
    let mut tui = Tui::new(app);
    tui.prefs = prefs;
    let wake = tx.clone();
    tui.updates = Updates::with(Target::of_this(), Arc::new(move || drop(wake.send(Msg::Wake))));
    tui.check_updates = start.check_updates;
    tui.sidebar_width = start.sidebar_width;
    if std::env::var(UPDATED_FROM).is_ok_and(|v| v != update::CURRENT) {
        tui.updates.state = State::Updated;
    }

    let mut terminal = ratatui::init();
    let _ = execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste);
    std::thread::spawn(move || {
        while let Ok(e) = event::read() {
            if tx.send(Msg::Input(e)).is_err() {
                return;
            }
        }
    });

    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|f| tui.draw(f))?;
            if tui.quit {
                return Ok(());
            }
            let first = match rx.recv_timeout(IDLE_REDRAW) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            };
            for msg in std::iter::once(first).chain(rx.try_iter()) {
                match msg {
                    Msg::Input(Event::Key(k)) => tui.key(k),
                    Msg::Input(Event::Mouse(m)) => tui.mouse(m),
                    Msg::Input(Event::Paste(text)) => tui.paste(&text),
                    Msg::Input(_) | Msg::Wake => {}
                }
            }
        }
    })();

    // Never lose a comment being written; an agent waiting gets the review as it is, unless
    // this is a restart for an update.
    tui.close_editor();
    if !tui.restart {
        tui.app.leave();
    }
    let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
    ratatui::restore();
    if tui.app.finished {
        println!("Review ended: the agent gets the result.");
    }
    result.map_err(|e| e.to_string())?;
    if tui.restart {
        return restart(&tui.updates);
    }
    Ok(())
}

/// Set for the new version started after an update: the version it replaced.
const UPDATED_FROM: &str = "AFTERSIGHT_UPDATED_FROM";

/// Start the version just put in place, with the same arguments, in this process.
fn restart(updates: &Updates) -> Result<(), String> {
    let binary = updates.binary().ok_or("nothing was updated")?;
    let mut command = std::process::Command::new(&binary);
    command.args(std::env::args_os().skip(1)).env(UPDATED_FROM, update::CURRENT);
    #[cfg(unix)]
    {
        let error = std::os::unix::process::CommandExt::exec(&mut command);
        Err(format!("could not start {}: {error}", binary.display()))
    }
    #[cfg(not(unix))]
    {
        let status = command.status().map_err(|e| e.to_string())?;
        std::process::exit(status.code().unwrap_or(1))
    }
}

#[cfg(test)]
mod tests;
