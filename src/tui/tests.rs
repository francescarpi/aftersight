//! The terminal version drawn into a buffer in memory, with the real background threads loading
//! a throwaway repository.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::Tui;
use crate::app::{App, ViewMode};
use crate::diff::Row;
use crate::git::Scope;
use crate::handoff::{Outcome, Review};
use crate::testutil::{TempRepo, numbered, numbered_with};

struct Harness {
    tui: Tui,
    term: Terminal<TestBackend>,
    _repo: TempRepo,
}

impl Harness {
    fn open(repo: TempRepo) -> Self {
        let mut app = App::with_waker(Arc::new(|| {}), ViewMode::Unified, true);
        app.open(&repo.root());
        let term = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let mut h = Harness { tui: Tui::new(app), term, _repo: repo };
        h.settle("first diff", |app| app.snapshot.is_some() && app.loaded.is_some());
        h
    }

    fn frame(&mut self) {
        let tui = &mut self.tui;
        self.term.draw(|f| tui.draw(f)).unwrap();
    }

    fn settle(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        loop {
            self.frame();
            if done(&self.tui.app) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn press(&mut self, code: KeyCode) {
        self.tui.key(KeyEvent::new(code, KeyModifiers::NONE));
        self.frame();
    }

    /// The screen as text, one line per row.
    fn screen(&self) -> String {
        let buf = self.term.backend().buffer();
        (0..buf.area.height)
            .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn typing(&mut self, text: &str) {
        for c in text.chars() {
            self.press(KeyCode::Char(c));
        }
    }

    /// Move the line cursor to the row of the line that reads `text`.
    fn cursor_to(&mut self, text: &str) {
        let loaded = self.tui.app.loaded.clone().unwrap();
        let row = (self.tui.app.layout.rows.iter())
            .position(|r| matches!(*r, Row::Line(h, l) if loaded.diff.line((h, l)).text == text))
            .unwrap_or_else(|| panic!("no line {text:?}"));
        self.press(KeyCode::Char('g'));
        while self.tui.cursor < row {
            self.press(KeyCode::Char('j'));
        }
        assert_eq!(self.tui.cursor, row);
    }

    /// Side by side: move the line cursor to the row whose new side reads `text`.
    fn cursor_to_split(&mut self, text: &str) {
        let loaded = self.tui.app.loaded.clone().unwrap();
        let row = (self.tui.app.layout.rows.iter())
            .position(|r| matches!(*r, Row::Pair(_, Some(n)) if loaded.diff.line(n).text == text))
            .unwrap_or_else(|| panic!("no line {text:?}"));
        self.press(KeyCode::Char('g'));
        while self.tui.cursor < row {
            self.press(KeyCode::Char('j'));
        }
    }

    fn show(&mut self, path: &str) {
        self.tui.app.select(path.into());
        self.settle(path, |app| app.loaded.as_ref().is_some_and(|l| l.key.path == path));
    }

    fn selected(&self) -> String {
        self.tui.app.selected.clone().unwrap_or_default()
    }
}

/// Two committed files, both changed, and one untracked.
fn repo() -> TempRepo {
    let repo = TempRepo::new();
    repo.write("a.txt", &numbered(100));
    repo.write("src/b.rs", "fn main() {}\n");
    repo.commit_all("init");
    repo.write("a.txt", &numbered_with(100, &[(50, "changed fifty")]));
    repo.write("src/b.rs", "fn main() {\n    println!(\"hi\");\n}\n");
    repo.write("new.md", "# New\n");
    repo
}

#[test]
fn shows_the_files_and_the_diff() {
    let mut h = Harness::open(repo());
    let screen = h.screen();
    for text in ["AfterSight", "a.txt", "src/b.rs", "new.md", "TO REVIEW 3", "0 of 3 reviewed"] {
        assert!(screen.contains(text), "{text:?} missing in:\n{screen}");
    }
    // Folders come first, as in the window.
    assert_eq!(h.selected(), "src/b.rs");
    assert!(screen.contains("println!(\"hi\");"), "{screen}");

    h.tui.app.select("a.txt".into());
    h.settle("a.txt", |app| app.loaded.as_ref().is_some_and(|l| l.key.path == "a.txt"));
    let screen = h.screen();
    assert!(screen.contains("line 50") && screen.contains("changed fifty"), "{screen}");
}

#[test]
fn keys_move_between_files_and_scopes() {
    let mut h = Harness::open(repo());
    let order: Vec<String> = h.tui.app.visible_files().iter().map(|f| f.path.clone()).collect();
    h.press(KeyCode::Char('n'));
    assert_eq!(h.selected(), order[1]);
    h.press(KeyCode::Char('p'));
    h.press(KeyCode::Char('p'));
    assert_eq!(h.selected(), order[0]);

    h.press(KeyCode::Char('3'));
    assert_eq!(h.tui.app.scope, Scope::Unstaged);
    h.press(KeyCode::Tab);
    assert_eq!(h.tui.app.scope, Scope::All);
    h.press(KeyCode::BackTab);
    assert_eq!(h.tui.app.scope, Scope::Unstaged);

    // Nothing staged: the diff pane says so instead of showing a file.
    h.press(KeyCode::Char('2'));
    assert_eq!(h.tui.app.selected, None);
}

#[test]
fn every_file_draws_in_every_scope() {
    let mut h = Harness::open(repo());
    for view in [ViewMode::Unified, ViewMode::Split] {
        h.tui.app.view = view;
        for scope in ['1', '2', '3'] {
            h.press(KeyCode::Char(scope));
            let files: Vec<String> = h.tui.app.visible_files().iter().map(|f| f.path.clone()).collect();
            for path in files {
                h.tui.app.select(path.clone());
                h.settle(&path, |app| app.loaded.as_ref().is_some_and(|l| l.key.path == path));
                // Scrolling past either end, and sideways, and expanding, must not panic.
                for key in "Gelhgekh".chars() {
                    h.press(KeyCode::Char(key));
                }
            }
        }
    }
}

#[test]
fn scrolls_and_stays_within_the_diff() {
    let repo = TempRepo::new();
    repo.write("long.txt", &numbered(10));
    repo.commit_all("init");
    repo.write("long.txt", &numbered(200));
    let mut h = Harness::open(repo);
    // `j` moves the line cursor; the view only follows once it reaches the bottom.
    // It starts on the first row that is not blank.
    assert_eq!(h.tui.cursor, 1);
    h.press(KeyCode::Char('j'));
    assert_eq!((h.tui.cursor, h.tui.app.scroll.offset), (2, 0.0));
    h.press(KeyCode::PageDown);
    assert!(h.tui.app.scroll.offset > 0.0);
    h.press(KeyCode::End);
    let max = h.tui.app.scroll.content_h - h.tui.app.scroll.viewport_h;
    assert_eq!(h.tui.app.scroll.offset, max);
    assert!(h.screen().contains("line 200"), "{}", h.screen());
    assert_eq!(h.tui.cursor, h.tui.app.layout.rows.len() - 2, "the last row with something");
    h.press(KeyCode::Char('g'));
    assert_eq!((h.tui.cursor, h.tui.app.scroll.offset), (1, 0.0));
}

#[test]
fn marking_reviewed_moves_on_and_regroups() {
    let mut h = Harness::open(repo());
    let first = h.selected();
    h.press(KeyCode::Char(' '));
    assert!(h.tui.app.reviews.is_reviewed(h.tui.app.snapshot.as_ref().unwrap().files.iter().find(|f| f.path == first).unwrap()));
    assert_ne!(h.selected(), first);
    let screen = h.screen();
    assert!(screen.contains("REVIEWED 1") && screen.contains("1 of 3 reviewed"), "{screen}");
}

#[test]
fn marking_every_file_as_reviewed() {
    let mut h = Harness::open(repo());
    h.press(KeyCode::Char('A'));
    assert!(h.tui.app.all_reviewed() && !h.tui.quit);
    assert!(h.screen().contains("3 of 3 reviewed"), "{}", h.screen());
}

#[test]
fn clicking_a_file_selects_it() {
    let mut h = Harness::open(repo());
    let target = h.tui.app.visible_files()[2].path.clone();
    let row = h.tui.list_rows.iter().position(|r| *r == super::ListRow::File(target.clone())).unwrap();
    let area = h.tui.list_area;
    h.tui.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 2,
        row: area.y + row as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(h.selected(), target);
}

#[test]
fn quits_on_q_and_ctrl_c() {
    let mut h = Harness::open(repo());
    h.press(KeyCode::Char('q'));
    assert!(h.tui.quit);
    h.tui.quit = false;
    h.tui.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(h.tui.quit);
}

#[test]
fn esc_closes_and_gives_the_comments() {
    let mut h = Harness::open(repo());
    let review = Review::of(h._repo.path()).unwrap();
    // What is open goes first.
    h.press(KeyCode::Char('?'));
    h.press(KeyCode::Esc);
    h.press(KeyCode::Char('V'));
    h.press(KeyCode::Esc);
    assert!(!h.tui.quit);

    // Without comments it just quits.
    h.press(KeyCode::Esc);
    assert!(h.tui.quit && !h.tui.app.finished);
    h.tui.quit = false;

    h.press(KeyCode::Char('C'));
    h.typing("redo");
    h.press(KeyCode::Esc);
    assert!(!h.tui.quit, "it closes the comment");
    h.press(KeyCode::Esc);
    assert!(h.tui.quit && h.tui.app.finished);
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.feedback[0].text, "redo");
}

#[test]
fn the_agent_bar_says_who_is_waiting() {
    let mut h = Harness::open(repo());
    assert!(!h.screen().contains("waiting"));
    Review::of(h._repo.path()).unwrap().request(Some("Renamed things")).unwrap();
    h.tui.app.refresh();
    h.settle("the request", |app| app.handoff.request.is_some());
    let screen = h.screen();
    assert!(screen.contains("An agent is waiting for your review") && screen.contains("Renamed things"), "{screen}");
}

#[test]
fn commenting_on_a_file_and_on_lines() {
    let mut h = Harness::open(repo());
    h.show("a.txt");

    // On the file: plain keys are text while the panel is open, and Esc keeps it.
    h.press(KeyCode::Char('c'));
    assert!(h.screen().contains("Request changes"), "{}", h.screen());
    h.typing("why? q");
    h.press(KeyCode::Esc);
    assert!(!h.tui.quit);
    assert_eq!(h.tui.app.handoff.drafts.len(), 1);
    assert_eq!((h.tui.app.handoff.drafts[0].path.as_str(), h.tui.app.handoff.drafts[0].text.as_str()), ("a.txt", "why? q"));

    // On lines: `V` and the cursor pick them, on the side of the first one.
    h.cursor_to("changed fifty");
    h.press(KeyCode::Char('V'));
    h.press(KeyCode::Char('j'));
    h.press(KeyCode::Char('c'));
    assert!(h.screen().contains("a.txt, lines 50-51"), "{}", h.screen());
    h.typing("not like this");
    h.press(KeyCode::Esc);
    let lines = h.tui.app.handoff.drafts[1].lines.clone().unwrap();
    assert_eq!((lines.old, lines.start, lines.end, lines.code.as_str()), (false, 50, 51, "changed fifty\nline 51"));
    assert!(h.tui.anchor.is_none());
    assert!(h.screen().contains('◆'), "the mark where the comment ends:\n{}", h.screen());

    // A deleted line is on the old side.
    h.cursor_to("line 50");
    h.press(KeyCode::Char('V'));
    h.press(KeyCode::Char('c'));
    h.typing("x");
    h.press(KeyCode::Esc);
    let lines = h.tui.app.handoff.drafts[2].lines.clone().unwrap();
    assert_eq!((lines.old, lines.start, lines.end), (true, 50, 50));

    // The list opens a comment again; emptying it removes it.
    h.press(KeyCode::Char('L'));
    assert!(h.screen().contains("Comments for the agent"), "{}", h.screen());
    h.press(KeyCode::Enter);
    assert_eq!(h.tui.app.comment.as_ref().unwrap().comment.text, "why? q");
    for _ in 0..6 {
        h.press(KeyCode::Backspace);
    }
    h.press(KeyCode::Esc);
    assert_eq!(h.tui.app.handoff.drafts.len(), 2);

    // On the whole change.
    h.press(KeyCode::Char('C'));
    assert!(h.screen().contains("Comment on the whole change"));
    h.tui.paste("all\r\nof it");
    h.press(KeyCode::Esc);
    assert_eq!(h.tui.app.handoff.drafts[2].text, "all\nof it");
    assert_eq!(h.tui.app.handoff.drafts[2].path, "");
}

#[test]
fn ending_the_review_gives_the_comments_and_closes() {
    let mut h = Harness::open(repo());
    let review = Review::of(h._repo.path()).unwrap();
    review.request(Some("Did things")).unwrap();
    h.tui.app.refresh();
    h.settle("the request", |app| app.handoff.request.is_some());

    // Nothing to tell yet.
    assert!(h.screen().contains("F close and notify agent"), "{}", h.screen());
    h.press(KeyCode::Char('F'));
    assert!(!h.tui.quit);

    h.show("a.txt");
    h.press(KeyCode::Char('c'));
    h.typing("redo");
    h.press(KeyCode::Esc);
    for _ in 0..3 {
        h.press(KeyCode::Char(' '));
    }
    h.tui.app.refresh();
    h.settle("the marks", |app| app.all_reviewed());
    assert!(!h.tui.quit, "reviewing everything does not close it");
    assert_eq!(h.tui.app.handoff.drafts.len(), 1);

    // A click on it does the same as the key.
    let at = h.tui.end_area;
    h.tui.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: at.x + 1,
        row: at.y,
        modifiers: KeyModifiers::NONE,
    });
    h.frame();
    assert!(h.tui.quit);
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.outcome(), Outcome::ChangesRequested);
    assert_eq!(status.feedback[0].text, "redo");
}

#[test]
fn dragging_over_the_diff_picks_lines() {
    let mut h = Harness::open(repo());
    h.show("a.txt");
    h.frame();
    let area = h.tui.diff_area;
    let mouse = |kind, row| MouseEvent { kind, column: area.x + 3, row: area.y + row, modifiers: KeyModifiers::NONE };
    // Rows 2 to 4 are the context lines 47 to 49 (after a gap and the hunk header).
    h.tui.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 2));
    h.tui.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 4));
    h.tui.mouse(mouse(MouseEventKind::Up(MouseButton::Left), 4));
    assert_eq!((h.tui.anchor, h.tui.cursor), (Some(2), 4));
    assert_eq!(h.tui.picked_lines(), Some((false, 47, 49)));
    // A deleted line in the middle is on the other side: it is left out.
    h.tui.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 5));
    assert_eq!(h.tui.picked_lines(), Some((false, 47, 49)));
}

#[test]
fn side_by_side_keeps_each_half_in_its_place() {
    let repo = TempRepo::new();
    repo.write("w.txt", "short\nsame\n");
    repo.commit_all("init");
    // Wide characters, and a line far longer than a half.
    repo.write("w.txt", &format!("漢字の行です\nsame\n{}\n", "x".repeat(300)));
    let mut h = Harness::open(repo);
    h.press(KeyCode::Char('v'));
    assert_eq!(h.tui.app.view, ViewMode::Split);
    let screen = h.screen();
    assert!(screen.contains("Side by side"), "{screen}");
    // The old and new versions of the first line share a row.
    let row = screen.lines().find(|l| l.contains("short")).expect("the old line");
    // (Each wide character takes two cells: the buffer has a blank after it.)
    assert!(row.replace(' ', "").contains("漢字の行です"), "{screen}");
    // The separator between the halves is in the same column on every row of code.
    let buf = h.term.backend().buffer().clone();
    let area = h.tui.diff_area;
    let columns: std::collections::HashSet<u16> = (area.y..area.y + area.height)
        .filter_map(|y| (area.x..area.x + area.width).find(|&x| buf[(x, y)].symbol() == "│"))
        .collect();
    assert_eq!(columns.len(), 1, "separator columns: {columns:?}\n{screen}");

    // `v` again, with the cursor on a line: it stays on that line.
    h.cursor_to_split("same");
    h.press(KeyCode::Char('v'));
    let loaded = h.tui.app.loaded.clone().unwrap();
    let Row::Line(hk, l) = h.tui.app.layout.rows[h.tui.cursor] else { panic!("not on a line") };
    assert_eq!(loaded.diff.line((hk, l)).text, "same");
}

#[test]
fn clicking_the_left_half_picks_the_old_side() {
    let mut h = Harness::open(repo());
    h.show("a.txt");
    h.press(KeyCode::Char('v'));
    // The row with the deleted line 50 on the left and the added one on the right.
    let pair = (h.tui.app.layout.rows.iter()).position(|r| matches!(*r, Row::Pair(Some(o), Some(n)) if o != n)).unwrap();
    let area = h.tui.diff_area;
    let at = |x| MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: area.y + pair as u16, modifiers: KeyModifiers::NONE };
    h.tui.mouse(at(area.x + 2));
    h.tui.anchor = Some(h.tui.cursor);
    assert_eq!(h.tui.picked_lines(), Some((true, 50, 50)), "the deleted line, on the left");
    h.tui.mouse(at(area.x + area.width - 5));
    h.tui.anchor = Some(h.tui.cursor);
    assert_eq!(h.tui.picked_lines(), Some((false, 50, 50)), "the added line, on the right");
}

#[test]
fn expanding_folds() {
    let mut h = Harness::open(repo());
    h.show("a.txt");
    h.settle("the whole file", |app| app.loaded.as_ref().is_some_and(|l| !l.diff.source.is_empty()));
    h.frame();
    // Lines 1-46 are hidden above the hunk, 54-100 after it.
    assert_eq!(h.tui.app.layout.hidden, [46, 47]);
    h.press(KeyCode::Char('g'));
    assert_eq!(h.tui.app.layout.rows[h.tui.cursor], Row::Hunk(0));
    assert!(h.screen().contains("show 20 more lines"), "{}", h.screen());
    h.press(KeyCode::Char('e'));
    assert_eq!(h.tui.app.layout.hidden, [26, 47]);
    assert_eq!(h.tui.app.layout.rows[h.tui.cursor], Row::Hunk(0), "the cursor stays on the header");
    h.press(KeyCode::Char('E'));
    assert_eq!(h.tui.app.layout.hidden[0], 0);

    // The fold after the last hunk opens downwards.
    h.press(KeyCode::Char('G'));
    assert_eq!(h.tui.app.layout.rows[h.tui.cursor], Row::Fold(1));
    h.press(KeyCode::Char('e'));
    assert_eq!(h.tui.app.layout.hidden[1], 27);
    assert!(h.screen().contains("line 73"), "{}", h.screen());
}

#[test]
fn shift_k_and_j_show_more_of_the_hunk() {
    let mut h = Harness::open(repo());
    h.show("a.txt");
    h.settle("the whole file", |app| app.loaded.as_ref().is_some_and(|l| !l.diff.source.is_empty()));
    h.frame();
    assert_eq!(h.tui.app.layout.hidden, [46, 47]);
    h.press(KeyCode::Char('g'));
    h.press(KeyCode::Char('j'));
    let line = h.tui.line_of(h.tui.cursor);
    assert_eq!(line, Some((false, 47)));
    h.press(KeyCode::Char('J'));
    assert_eq!(h.tui.app.layout.hidden, [46, 27]);
    assert!(h.screen().contains("line 73"), "the new lines are in sight: {}", h.screen());
    h.press(KeyCode::Char('g'));
    h.press(KeyCode::Char('j'));
    h.press(KeyCode::Char('K'));
    assert_eq!(h.tui.app.layout.hidden, [26, 27]);
    assert!(h.screen().contains("line 27"), "{}", h.screen());
    assert_eq!(h.tui.line_of(h.tui.cursor), line, "the cursor stays on its line");
}

#[test]
fn filtering_files() {
    let mut h = Harness::open(repo());
    h.press(KeyCode::Char('/'));
    h.typing("B.r");
    assert_eq!(h.tui.app.visible_files().iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["src/b.rs"]);
    assert_eq!(h.selected(), "src/b.rs");
    h.typing("q");
    assert!(!h.tui.quit, "q is text while typing");
    assert!(h.screen().contains("No files match"), "{}", h.screen());
    h.press(KeyCode::Backspace);
    h.press(KeyCode::Enter);
    assert!(!h.tui.filtering);
    assert_eq!(h.tui.app.filter, "B.r", "the filter stays");
    h.press(KeyCode::Esc);
    assert_eq!(h.tui.app.filter, "", "Esc clears it");
    assert_eq!(h.tui.app.visible_files().len(), 3);
}

#[test]
fn the_sidebar_is_a_tree_that_folds() {
    let mut h = Harness::open(repo());
    let screen = h.screen();
    // Files under their folder, by name.
    assert!(screen.contains("▾ src") && screen.contains("  M   b.rs "), "{screen}");
    let click = |h: &mut Harness, row: super::ListRow| {
        let at = h.tui.list_rows.iter().position(|r| *r == row).unwrap();
        let area = h.tui.list_area;
        h.tui.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 2,
            row: area.y + at as u16,
            modifiers: KeyModifiers::NONE,
        });
        h.frame();
    };
    // A folder folds with a click, and so does a section.
    let folder = h.tui.list_rows.iter().find(|r| matches!(r, super::ListRow::Fold(k) if k.ends_with(":src/"))).cloned().unwrap();
    click(&mut h, folder.clone());
    assert!(h.screen().contains("▸ src") && !h.tui.list_rows.contains(&super::ListRow::File("src/b.rs".into())));
    click(&mut h, folder);
    assert!(h.tui.list_rows.contains(&super::ListRow::File("src/b.rs".into())));
    click(&mut h, super::ListRow::Fold(crate::ui::sidebar::TODO_KEY.into()));
    assert!(!h.tui.list_rows.iter().any(|r| matches!(r, super::ListRow::File(_))), "{}", h.screen());

    // With everything reviewed, the empty section says so.
    click(&mut h, super::ListRow::Fold(crate::ui::sidebar::TODO_KEY.into()));
    for path in ["a.txt", "new.md", "src/b.rs"] {
        h.tui.app.toggle_reviewed(path);
    }
    h.frame();
    assert!(h.screen().contains("All files reviewed") && h.screen().contains("REVIEWED 3"), "{}", h.screen());
}

#[test]
fn the_help_lists_the_keys() {
    let mut h = Harness::open(repo());
    h.press(KeyCode::Char('?'));
    let screen = h.screen();
    assert!(screen.contains("Keys") && screen.contains("comment on the whole change"), "{screen}");
    h.press(KeyCode::Char('n'));
    assert_eq!(h.tui.app.selected.as_deref(), Some("src/b.rs"), "keys do not reach the review behind it");
    h.press(KeyCode::Char('q'));
    assert!(h.tui.help.is_none() && !h.tui.quit, "q closes the help, not the app");
}

#[test]
fn choosing_a_theme() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::open(repo());
    h.tui.prefs = Some(dir.path().to_owned());
    let first = crate::theme::pal().id;

    // Moving through the list shows each theme; Esc goes back.
    h.press(KeyCode::Char('t'));
    assert!(h.screen().contains("Dracula"), "{}", h.screen());
    h.press(KeyCode::Char('j'));
    assert_ne!(crate::theme::pal().id, first);
    h.press(KeyCode::Esc);
    assert_eq!(crate::theme::pal().id, first);
    assert!(!dir.path().join(super::PREFS_FILE).exists());

    // Enter keeps it, and the next start uses it.
    h.press(KeyCode::Char('t'));
    h.press(KeyCode::Char('j'));
    h.press(KeyCode::Char('j'));
    let chosen = crate::theme::pal().id;
    h.press(KeyCode::Enter);
    assert!(h.tui.themes.is_none());
    assert_eq!(super::read_prefs(Some(dir.path()))["theme"], chosen);
    crate::theme::set_theme(first);
    super::load_settings(Some(dir.path()));
    assert_eq!(crate::theme::pal().id, chosen);
    crate::theme::set_theme(first);
}

#[test]
fn the_view_is_kept_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::open(repo());
    h.tui.prefs = Some(dir.path().to_owned());
    assert_eq!(super::load_settings(Some(dir.path())).view, ViewMode::Unified);
    h.press(KeyCode::Char('v'));
    assert_eq!(super::load_settings(Some(dir.path())).view, ViewMode::Split);
    assert_eq!(crate::shared::get(dir.path(), crate::shared::VIEW).as_deref(), Some("split"), "for the window too");
    h.press(KeyCode::Char('v'));
    assert_eq!(super::load_settings(Some(dir.path())).view, ViewMode::Unified);
}

#[test]
fn the_view_and_sidebar_chosen_in_the_window_are_used() {
    let dir = tempfile::tempdir().unwrap();
    // Kept by older versions: the terminal's own over the app's.
    std::fs::write(dir.path().join(super::PREFS_FILE), r#"{"theme":"nord","sidebar_open":"false"}"#).unwrap();
    std::fs::write(dir.path().join("app.ron"), r#"{"view":"split","theme":"dracula"}"#).unwrap();
    let before = crate::theme::pal().id;
    let start = super::load_settings(Some(dir.path()));
    assert_eq!((start.view, start.sidebar_open), (ViewMode::Split, false));
    assert_eq!(crate::theme::pal().id, "nord", "the terminal keeps its own theme");
    crate::theme::set_theme(before);

    // What the window saved last counts over both.
    crate::shared::set(dir.path(), &[("view", "unified"), ("sidebar_open", "true")]).unwrap();
    let start = super::load_settings(Some(dir.path()));
    assert_eq!((start.view, start.sidebar_open), (ViewMode::Unified, true));
    crate::theme::set_theme(before);
}

#[test]
fn reducing_the_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::open(repo());
    h.tui.prefs = Some(dir.path().to_owned());
    h.press(KeyCode::Char('s'));
    assert!(!h.tui.app.sidebar_open);
    assert!(!super::load_settings(Some(dir.path())).sidebar_open, "kept for the next start");
    let screen = h.screen();
    assert!(screen.contains("0/3") && !screen.contains("TO REVIEW"), "{screen}");

    // A mark per file, in the order `n` / `p` follow; a click picks one.
    let order: Vec<String> = h.tui.app.visible_files().iter().map(|f| f.path.clone()).collect();
    let files: Vec<String> = (h.tui.list_rows.iter())
        .filter_map(|r| if let super::ListRow::File(p) = r { Some(p.clone()) } else { None })
        .collect();
    assert_eq!(files, order);
    h.press(KeyCode::Char(' '));
    assert!(h.screen().contains("1/3") && h.screen().contains('✓'), "{}", h.screen());
    let row = h.tui.list_rows.iter().position(|r| *r == super::ListRow::File(order[2].clone())).unwrap();
    let area = h.tui.list_area;
    h.tui.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 1,
        row: area.y + row as u16,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(h.selected(), order[2]);

    // The filter is in the whole sidebar: `/` brings it back.
    h.press(KeyCode::Char('/'));
    assert!(h.tui.app.sidebar_open && h.tui.filtering);
    assert!(super::load_settings(Some(dir.path())).sidebar_open);
}

#[test]
fn the_update_bar_says_what_u_does() {
    use crate::update::State;
    let mut h = Harness::open(repo());
    assert!(!h.screen().contains("AfterSight 9.9.9"));
    h.tui.updates.state = State::Failed("could not reach GitHub".into(), None);
    h.frame();
    let screen = h.screen();
    assert!(screen.contains("Could not update: could not reach GitHub") && screen.contains("U look again"), "{screen}");
    h.tui.updates.state = State::Updated;
    h.frame();
    assert!(h.screen().contains(&format!("Updated to AfterSight {}", crate::update::CURRENT)));
    // Gone at the next key.
    h.press(KeyCode::Char('j'));
    assert_eq!(h.tui.updates.state, State::Idle);
    assert!(!h.screen().contains("Updated to"));
}

/// Like the window, an added or deleted line is tinted across the whole pane, not only under
/// its text; the same for hunk headers.
#[test]
fn line_colors_fill_the_row() {
    let mut h = Harness::open(repo());
    h.show("src/b.rs");
    let buf = h.term.backend().buffer().clone();
    let right = h.tui.diff_area.right() - 1;
    for y in h.tui.diff_area.top()..h.tui.diff_area.bottom() {
        let row: String = (h.tui.diff_area.left()..right).map(|x| buf[(x, y)].symbol()).collect();
        if row.contains("+ fn main() {") || row.contains("@@ -1 +1 @@") {
            let start = buf[(h.tui.diff_area.left() + 12, y)].bg;
            assert_eq!(buf[(right, y)].bg, start, "row {y} ends in another color: {row}");
        }
    }
}

/// Dragging the line between the file list and the diff resizes the list, within its limits,
/// and the width is kept for the next start.
#[test]
fn dragging_the_separator_resizes_the_sidebar() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::open(repo());
    h.tui.prefs = Some(dir.path().to_owned());
    let mouse = |h: &mut Harness, kind, column| {
        h.tui.mouse(MouseEvent { kind, column, row: 10, modifiers: KeyModifiers::NONE });
        h.frame();
    };
    let sep = h.tui.list_area.right();
    let before = h.tui.list_area.width;
    let selected = h.selected();
    mouse(&mut h, MouseEventKind::Down(MouseButton::Left), sep);
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), sep + 10);
    assert_eq!(h.tui.list_area.width, before + 10);
    assert_eq!(h.selected(), selected, "nor a click on a file, nor lines picked");
    assert!(h.tui.anchor.is_none());

    // Not narrower than the minimum, nor wider than half the screen.
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), 2);
    assert_eq!(h.tui.list_area.width, super::draw::SIDEBAR_MIN);
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), 119);
    assert_eq!(h.tui.list_area.width, 60);
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), 40);
    mouse(&mut h, MouseEventKind::Up(MouseButton::Left), 40);
    assert_eq!(h.tui.list_area.width, 40);
    assert_eq!(super::load_settings(Some(dir.path())).sidebar_width, Some(40));

    // After that, a drag over the diff picks lines again.
    let x = h.tui.diff_area.x + 20;
    mouse(&mut h, MouseEventKind::Drag(MouseButton::Left), x);
    assert_eq!(h.tui.list_area.width, 40);
}

#[test]
fn pictures_are_drawn_before_and_after() {
    let repo = TempRepo::new();
    repo.write("a.png", crate::images::png(20, 10, [255, 0, 0, 255]));
    repo.commit_all("init");
    repo.write("a.png", crate::images::png(10, 20, [0, 0, 255, 255]));
    let mut h = Harness::open(repo);
    h.show("a.png");
    let screen = h.screen();
    assert!(screen.contains("Before 20 × 10 px") && screen.contains("After 10 × 20 px"), "{screen}");
    let area = h.tui.diff_area;
    let buf = h.term.backend().buffer();
    let count = |color| {
        let cells = (area.top()..area.bottom()).flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)));
        cells.filter(|&at| buf[at].symbol() == "▀" && buf[at].fg == color).count()
    };
    // Two rows of pixels per character.
    assert_eq!(count(ratatui::style::Color::Rgb(255, 0, 0)), 20 * 5);
    assert_eq!(count(ratatui::style::Color::Rgb(0, 0, 255)), 10 * 10);
}
