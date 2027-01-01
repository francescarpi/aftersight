//! Tests of a whole window without a screen: egui draws frames in memory, so these run the
//! real app (background threads, git, the views) against throwaway repositories.

use std::time::{Duration, Instant};

use eframe::egui::{self, Pos2, RawInput, Rect, vec2};

use crate::app::{App, ImageMode, Shared, ViewMode};
use crate::diff::{Expand, Row};
use crate::fonts::Fonts;
use crate::git::Scope;
use crate::handoff::{Comment, Outcome, Review};
use crate::images;
use crate::settings::Settings;
use crate::testutil::{TempRepo, numbered, numbered_with};
use crate::theme;
use crate::update::Updates;

struct Harness {
    ctx: egui::Context,
    app: App,
    shared: Shared,
    _repo: TempRepo,
}

impl Harness {
    /// A window showing `repo`, once its file list and the first diff have loaded.
    fn open(repo: TempRepo) -> Self {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        theme::set_theme(&settings.theme);
        theme::set_sizes(settings.ui_size, settings.code_size);
        theme::apply(&ctx);
        let mut fonts = Fonts::new(&ctx);
        fonts.update(&ctx, None, None);
        let updates = Updates::new(&ctx);
        let mut app = App::new(&ctx, ViewMode::Unified, true);
        app.open(&repo.root());
        let mut h = Harness { ctx, app, shared: Shared { settings, fonts, updates }, _repo: repo };
        h.settle("first diff", |app| app.snapshot.is_some() && app.loaded.is_some());
        h
    }

    fn input() -> RawInput {
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1300.0, 800.0))), ..Default::default() }
    }

    /// One normal frame.
    fn frame(&mut self) {
        let (app, shared) = (&mut self.app, &mut self.shared);
        self.ctx.run_ui(Self::input(), |ui| app.frame(ui, shared)).drop_without_applying_deltas();
    }

    /// One frame in which `key` is pressed (no modifiers).
    fn press(&mut self, key: egui::Key) {
        self.press_with(key, egui::Modifiers::NONE);
    }

    fn events(&mut self, events: Vec<egui::Event>) {
        let (app, shared) = (&mut self.app, &mut self.shared);
        self.ctx.run_ui(RawInput { events, ..Self::input() }, |ui| app.frame(ui, shared)).drop_without_applying_deltas();
    }

    /// Press the mouse at `from` and release it at `to`.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.events(vec![egui::Event::PointerMoved(from)]);
        self.events(vec![button(from, true)]);
        self.events(vec![egui::Event::PointerMoved(to)]);
        self.events(vec![button(to, false)]);
        self.frame();
    }

    /// One frame in which `text` is typed.
    fn type_text(&mut self, text: &str) {
        let mut input = Self::input();
        input.events.push(egui::Event::Text(text.to_owned()));
        let (app, shared) = (&mut self.app, &mut self.shared);
        self.ctx.run_ui(input, |ui| app.frame(ui, shared)).drop_without_applying_deltas();
    }

    fn press_with(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        let mut input = Self::input();
        if let (true, Some(c)) = (modifiers.is_none(), key.name().chars().next().filter(|_| key.name().len() == 1)) {
            // Like a real keyboard: the key and the text it types.
            input.events.push(egui::Event::Text(c.to_lowercase().to_string()));
        }
        input.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        });
        // Released too: egui takes a second press without it for the key repeating.
        input.events.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
        let (app, shared) = (&mut self.app, &mut self.shared);
        self.ctx.run_ui(input, |ui| app.frame(ui, shared)).drop_without_applying_deltas();
    }

    /// Draw frames until `done` holds (the background threads need a moment).
    fn settle(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        loop {
            self.frame();
            if done(&self.app) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Select `path` and wait until its diff (with the whole file, if it has one) is shown.
    fn show(&mut self, path: &str) {
        self.app.select(path.to_owned());
        self.settle(path, |app| {
            app.loaded.as_ref().is_some_and(|l| {
                l.key.path == path && (!crate::diff::has_both_sides(&l.diff) || !l.diff.source.is_empty())
            })
        });
        self.frame();
    }

    /// Wait for a read of the repository that starts now.
    fn refreshed(&mut self) {
        // One may be in progress: the second is sure to start after this call.
        for _ in 0..2 {
            let before = Instant::now();
            self.app.refresh();
            self.settle("a refresh", |app| app.last_refresh > before);
        }
    }

    fn paths(&self) -> Vec<String> {
        self.app.visible_files().iter().map(|f| f.path.clone()).collect()
    }
}

/// `two.txt`: 120 lines, two hunks far apart. `one.txt`: 3 lines, one hunk. Plus an
/// untracked file and a deleted one.
fn sample_repo() -> TempRepo {
    let repo = TempRepo::new();
    repo.write("two.txt", &numbered(120));
    repo.write("one.txt", &numbered(3));
    repo.write("gone.txt", &numbered(4));
    repo.commit_all("init");
    repo.write("two.txt", &numbered_with(120, &[(40, "forty"), (90, "ninety")]));
    repo.write("one.txt", &numbered_with(3, &[(3, "three")]));
    repo.remove("gone.txt");
    repo.write("src/new.rs", "fn main() {}\n");
    repo
}

#[test]
fn every_file_in_every_view_and_scope() {
    let mut h = Harness::open(sample_repo());
    for scope in [Scope::All, Scope::Unstaged, Scope::Staged] {
        h.app.set_scope(scope);
        for view in [ViewMode::Unified, ViewMode::Split] {
            h.app.view = view;
            for path in h.paths() {
                h.show(&path);
                let loaded = h.app.loaded.as_ref().unwrap();
                assert!(!loaded.diff.hunks.is_empty(), "{path} has no hunks");
                assert_eq!(h.app.layout.hidden.len(), loaded.diff.hunks.len() + 1);
            }
        }
    }
}

/// Regression: the selection changing during a frame (a sidebar click, the Reviewed
/// button) used to draw the new diff with the old diff's rows, and panic.
#[test]
fn selection_changes_in_the_middle_of_a_frame() {
    let mut h = Harness::open(sample_repo());
    h.show("one.txt");
    h.show("two.txt");
    for view in [ViewMode::Unified, ViewMode::Split] {
        h.app.view = view;
        for target in ["one.txt", "two.txt", "one.txt"] {
            h.frame();
            let (app, shared) = (&mut h.app, &mut h.shared);
            h.ctx
                .run_ui(Harness::input(), |ui| {
                    // What a click in the sidebar does, after the rows were built.
                    app.select(target.to_owned());
                    crate::ui::show(app, shared, ui);
                })
                .drop_without_applying_deltas();
        }
    }
}

#[test]
fn expanding_folds() {
    let mut h = Harness::open(sample_repo());
    h.show("two.txt");
    let count = |h: &Harness| h.app.layout.rows.iter().filter(|r| matches!(r, Row::Source { .. })).count();
    let hidden = |h: &Harness| h.app.layout.hidden.clone();

    // Default context is 3 lines: hidden 1..=36, 44..=86, 94..=120.
    assert_eq!(hidden(&h), vec![36, 43, 27]);
    assert_eq!(count(&h), 0);

    h.app.expand_fold(1, Expand::Down);
    h.app.expand_fold(1, Expand::Up);
    assert_eq!(hidden(&h), vec![36, 3, 27]);
    assert_eq!(count(&h), 40);

    // The last few lines open in one go and the two hunks join.
    h.app.expand_fold(1, Expand::All);
    assert_eq!(hidden(&h)[1], 0);
    assert!(!h.app.layout.rows.contains(&Row::Hunk(1)));

    // Kept per file and per view.
    h.show("one.txt");
    h.show("two.txt");
    assert_eq!(hidden(&h), vec![36, 0, 27]);
    h.app.view = ViewMode::Split;
    h.frame();
    assert_eq!(hidden(&h), vec![36, 0, 27]);

    // Line numbers of revealed lines match the file.
    h.app.expand_fold(0, Expand::Up);
    let loaded = h.app.loaded.clone().unwrap();
    for row in &h.app.layout.rows {
        if let Row::Source { old, new } = *row {
            assert_eq!(old, new, "no lines added or removed before line 90");
            assert_eq!(loaded.diff.source[new as usize - 1].text, format!("line {new}"));
        }
    }
}

#[test]
fn moving_between_files_and_reviewing() {
    let mut h = Harness::open(sample_repo());
    let paths = h.paths();
    assert_eq!(paths.len(), 4);
    h.show(&paths[0]);

    h.app.move_selection(1);
    assert_eq!(h.app.selected.as_deref(), Some(paths[1].as_str()));
    h.app.move_selection(-1);
    h.app.move_selection(-1);
    assert_eq!(h.app.selected.as_deref(), Some(paths[0].as_str()), "stays on the first file");

    // Marking the selected file as reviewed moves to the next one still to review.
    h.app.toggle_reviewed(&paths[0]);
    assert!(h.app.reviews.is_reviewed(h.app.snapshot.as_ref().unwrap().files.iter().find(|f| f.path == paths[0]).unwrap()));
    assert_ne!(h.app.selected.as_deref(), Some(paths[0].as_str()));
    h.frame();
}

#[test]
fn n_and_p_move_between_files() {
    let mut h = Harness::open(sample_repo());
    let paths = h.paths();
    h.show(&paths[0]);
    h.press(egui::Key::N);
    assert_eq!(h.app.selected.as_deref(), Some(paths[1].as_str()));
    h.press(egui::Key::N);
    assert_eq!(h.app.selected.as_deref(), Some(paths[2].as_str()));
    h.press(egui::Key::P);
    assert_eq!(h.app.selected.as_deref(), Some(paths[1].as_str()));
}

#[test]
fn shift_k_and_j_show_more_of_the_hunk() {
    let mut h = Harness::open(sample_repo());
    h.show("two.txt");
    let hidden = |h: &Harness| h.app.layout.hidden.clone();
    let shift = egui::Modifiers::SHIFT;
    assert_eq!(hidden(&h), [36, 43, 27]);

    // The hunk under the mouse.
    let first = h.app.layout.rows.iter().position(|r| *r == Row::Line(0, 0));
    h.app.hovered_row = first;
    h.press_with(egui::Key::K, shift);
    assert_eq!(hidden(&h), [16, 43, 27]);
    h.app.hovered_row = first;
    h.press_with(egui::Key::J, shift);
    assert_eq!(hidden(&h), [16, 23, 27]);
    // What is left, and then nothing more above.
    for _ in 0..2 {
        h.app.hovered_row = first;
        h.press_with(egui::Key::K, shift);
        assert_eq!(hidden(&h), [0, 23, 27]);
    }

    // Without the mouse, the one in the middle of the view: at the end, still in the lines
    // shown below the first hunk.
    h.app.hovered_row = None;
    h.app.pending_scroll = Some(h.app.scroll.content_h - h.app.scroll.viewport_h);
    h.frame();
    h.press_with(egui::Key::J, shift);
    assert_eq!(hidden(&h), [0, 3, 27]);

    // Once the hunks join they count as one: below the first is what follows the second.
    for left in [[0, 0, 27], [0, 0, 7], [0, 0, 0]] {
        h.app.hovered_row = h.app.layout.rows.iter().position(|r| *r == Row::Line(0, 0));
        h.press_with(egui::Key::J, shift);
        assert_eq!(hidden(&h), left);
    }
}

#[test]
fn space_marks_the_selected_file_as_reviewed() {
    let mut h = Harness::open(sample_repo());
    let reviewed = |h: &Harness, path: &str| {
        let files = &h.app.snapshot.as_ref().unwrap().files;
        h.app.reviews.is_reviewed(files.iter().find(|f| f.path == path).unwrap())
    };
    let first = h.app.selected.clone().unwrap();
    h.press(egui::Key::R);
    assert!(!reviewed(&h, &first), "`r` no longer marks");
    h.press(egui::Key::Space);
    assert!(reviewed(&h, &first));
    assert_ne!(h.app.selected.as_ref(), Some(&first), "on to the next one to review");
}

#[test]
fn commenting_and_approving_for_an_agent() {
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();
    review.request(Some("Did things")).unwrap();
    h.app.refresh();
    h.settle("the request", |app| app.handoff.request.as_deref() == Some("Did things"));

    // `c` opens the panel without typing a "c" in it; plain keys are text while it is open.
    h.show("two.txt");
    h.press(egui::Key::C);
    h.frame();
    h.frame();
    h.type_text("not ninety");
    h.press(egui::Key::R);
    h.press_with(egui::Key::Enter, egui::Modifiers::COMMAND);
    assert!(h.app.comment.is_none());
    assert_eq!(h.app.handoff.drafts[0].text, "not ninetyr");

    // Reviewing every file ends nothing by itself.
    for path in h.paths() {
        h.app.toggle_reviewed(&path);
    }
    h.refreshed();
    let status = review.status().unwrap();
    assert_eq!((status.outcome(), status.drafts), (Outcome::Pending, 1));
    assert!(!h.app.finished);

    // Ending the review does: the agent gets the comment, whose file goes back to pending.
    h.press_with(egui::Key::Enter, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
    assert!(h.app.finished, "the window closes, without waiting for the agent");
    h.app.leave();
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.outcome(), Outcome::ChangesRequested);
    assert_eq!(status.pending, ["two.txt"]);
    review.delivered(&status);

    // The next round, in a new window, with nothing to say.
    let root = h._repo.root();
    h.app.open(&root);
    review.request(None).unwrap();
    h.refreshed();
    assert!(!h.app.finished);
    h.app.end_review();
    assert!(!h.app.finished, "a file is still to review, and there are no comments");
    h.app.toggle_reviewed("two.txt");
    assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
    h.app.end_review();
    assert!(h.app.finished);
    assert_eq!(review.status().unwrap().outcome(), Outcome::Approved);
}

#[test]
fn ending_the_review_with_only_a_general_comment() {
    // With nothing reviewed, and with everything.
    for all in [false, true] {
        let mut h = Harness::open(sample_repo());
        let review = Review::of(h._repo.path()).unwrap();
        review.request(None).unwrap();
        h.refreshed();
        if all {
            for path in h.paths() {
                h.app.toggle_reviewed(&path);
            }
        }
        h.app.save_comment(Comment { text: "add tests".into(), ..Default::default() });
        h.app.end_review();
        assert!(h.app.finished);
        let status = review.wait(None, || false, |_| {}).unwrap();
        assert_eq!(status.outcome(), Outcome::ChangesRequested);
        assert_eq!(status.message().contains("Not reviewed yet"), !all);
        review.delivered(&status);
        // The window closes once the agent has the comment: that is no approval.
        h.app.leave();
        assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
    }
}

#[test]
fn a_review_ended_with_no_agent_waiting_is_kept_for_the_next() {
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();
    h.app.save_comment(Comment { path: "one.txt".into(), text: "shorter".into(), ..Default::default() });
    h.app.end_review();
    assert!(h.app.finished);
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.feedback[0].text, "shorter");
}

#[test]
fn closing_before_the_end_gives_the_comments_to_the_agent() {
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();

    // No agent waiting: closing keeps the comment as a draft for the next one.
    h.app.edit_comment(Comment { text: "why?".into(), ..Default::default() });
    h.app.leave();
    assert_eq!(h.app.handoff.drafts.len(), 1, "the comment being written is kept");
    assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);

    // With one waiting, a question on the whole change, nothing reviewed, and the window closed.
    review.request(Some("Did things")).unwrap();
    h.refreshed();
    let status = review.status().unwrap();
    assert_eq!((status.outcome(), status.drafts), (Outcome::Pending, 1), "still a draft while open");
    h.app.leave();
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.outcome(), Outcome::ChangesRequested);
    let message = status.message();
    assert!(message.contains("before going through every file"), "{message}");
    assert!(message.contains("## The whole change\nwhy?"), "{message}");
    for path in h.paths() {
        assert!(message.contains(&format!("- {path}\n")), "{path} is not reviewed yet: {message}");
    }
}

#[test]
fn marking_every_file_as_reviewed() {
    let mut h = Harness::open(sample_repo());
    // Only the files the filter leaves.
    h.app.filter = "two".into();
    h.app.filter_changed();
    h.press_with(egui::Key::A, egui::Modifiers::SHIFT);
    assert_eq!(h.app.review_progress(), (1, 4));
    h.app.filter.clear();
    h.app.filter_changed();

    // The check box of the section marks the rest; nothing ends by itself, and it is saved.
    let selected = h.app.selected.clone();
    h.frame();
    let x = 320.0 - 24.0;
    // Below the button that reduces the sidebar.
    let found = (150..300).step_by(6).map(|y| y as f32).find(|&y| {
        h.drag(Pos2::new(x, y), Pos2::new(x, y));
        h.app.review_progress().0 > 1
    });
    assert!(found.is_some(), "a check box to click");
    assert!(h.app.all_reviewed(), "the first one is the section's");
    assert_eq!(h.app.selected, selected);
    assert!(!h.app.finished);
    let root = h._repo.root();
    h.app.open(&root);
    h.settle("the repository again", |app| app.snapshot.is_some());
    assert!(h.app.all_reviewed());
}

#[test]
fn esc_closes_and_gives_the_comments() {
    use egui::{Key, Modifiers};
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();

    // What is open goes first: the filter, the settings, a comment, the list of comments.
    h.press_with(Key::P, Modifiers::COMMAND);
    h.frame();
    assert!(h.ctx.egui_wants_keyboard_input());
    h.press(Key::Escape);
    assert!(!h.app.finished && !h.ctx.egui_wants_keyboard_input(), "it leaves the filter");
    h.app.settings_open = true;
    h.frame();
    h.press(Key::Escape);
    assert!(!h.app.finished && !h.app.settings_open);
    h.app.edit_comment(Comment { text: "why?".into(), ..Default::default() });
    h.frame();
    h.frame();
    h.press(Key::Escape);
    assert!(!h.app.finished && h.app.comment.is_none());
    h.frame();
    let popup = egui::Id::unique("a list");
    egui::Popup::open_id(&h.ctx, popup);
    h.press(Key::Escape);
    assert!(!h.app.finished);
    egui::Popup::close_id(&h.ctx, popup);

    // Held down after closing something, it does nothing more.
    let down = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.app.settings_open = true;
    h.frame();
    h.events(vec![down.clone()]);
    assert!(!h.app.settings_open);
    h.events(vec![down]);
    assert!(!h.app.finished);
    let up = egui::Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
    h.events(vec![up]);

    // With a comment it ends the review, with no agent waiting too.
    h.press(Key::Escape);
    assert!(h.app.finished);
    let status = review.wait(None, || false, |_| {}).unwrap();
    assert_eq!(status.feedback[0].text, "why?");
}

#[test]
fn esc_without_comments_just_closes() {
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();
    review.request(None).unwrap();
    h.refreshed();
    h.press(egui::Key::Escape);
    assert!(h.app.finished);
    assert_eq!(review.status().unwrap().outcome(), Outcome::Pending, "files are still to review");
}

#[test]
fn reducing_the_sidebar() {
    let mut h = Harness::open(sample_repo());
    let paths = h.paths();
    h.show(&paths[0]);
    h.press_with(egui::Key::S, egui::Modifiers::COMMAND);
    assert!(!h.app.sidebar_open);
    h.app.toggle_reviewed(&paths[0]);
    h.frame();

    // Its marks select files: below the button and the progress, the first one to review.
    let first = h.paths()[0].clone();
    h.app.move_selection(2);
    assert_ne!(h.app.selected.as_ref(), Some(&first));
    let y = (150..260).step_by(6).map(|y| y as f32).find(|&y| {
        h.drag(Pos2::new(28.0, y), Pos2::new(28.0, y));
        h.app.selected.as_ref() == Some(&first)
    });
    assert!(y.is_some(), "a mark to click");

    // The filter needs the whole sidebar.
    h.press_with(egui::Key::P, egui::Modifiers::COMMAND);
    assert!(h.app.sidebar_open);
    h.press_with(egui::Key::S, egui::Modifiers::COMMAND);
    assert!(!h.app.sidebar_open);
}

#[test]
fn closing_with_everything_reviewed_approves() {
    let mut h = Harness::open(sample_repo());
    let review = Review::of(h._repo.path()).unwrap();
    for path in h.paths() {
        h.app.toggle_reviewed(&path);
    }
    h.app.leave();
    assert_eq!(review.status().unwrap().outcome(), Outcome::Pending, "no agent asked");

    review.request(None).unwrap();
    h.app.leave();
    assert_eq!(review.status().unwrap().outcome(), Outcome::Approved);

    // Opened again by the user: it stays, and going on with the review takes the approval back.
    let root = h._repo.root();
    h.app.open(&root);
    h.settle("the repository again", |app| app.snapshot.is_some());
    assert!(!h.app.finished);
    let path = h.paths()[0].clone();
    h.app.toggle_reviewed(&path);
    h.app.toggle_reviewed(&path);
    assert_eq!(review.status().unwrap().outcome(), Outcome::Pending);
}

#[test]
fn commenting_on_lines() {
    for view in [ViewMode::Unified, ViewMode::Split] {
        let mut h = Harness::open(sample_repo());
        h.app.view = view;
        // With an agent waiting its bar is there from the start, so the rows do not move.
        Review::of(h._repo.path()).unwrap().request(None).unwrap();
        h.app.refresh();
        h.settle("the request", |app| app.handoff.request.is_some());
        h.show("one.txt");
        // Find the first line, clicking down the line numbers.
        let x = 320.0;
        let y = (100..300)
            .step_by(8)
            .map(|y| y as f32)
            .find(|&y| {
                h.drag(Pos2::new(x, y), Pos2::new(x, y));
                h.app.comment.is_some()
            })
            .expect("a line to click");
        let lines = h.app.comment.take().unwrap().comment.lines.unwrap();
        assert_eq!((lines.old, lines.start, lines.end, lines.code.as_str()), (false, 1, 1, "line 1"));

        // Dragging takes several; the file is then commented, not just the line.
        h.drag(Pos2::new(x, y + theme::row_h()), Pos2::new(x, y));
        h.frame();
        h.type_text("merge these");
        h.press_with(egui::Key::Enter, egui::Modifiers::COMMAND);
        let draft = h.app.handoff.drafts[0].clone();
        assert_eq!(draft.place(), "one.txt, lines 1-2");
        assert_eq!(draft.text, "merge these");

        // Clicking where it ends edits it instead of starting another.
        let end = Pos2::new(x, y + theme::row_h());
        h.drag(end, end);
        assert_eq!(h.app.comment.take().unwrap().comment, draft);

        // It follows its lines when the file changes, and lets go when they are gone.
        h._repo.write("one.txt", &format!("new\n{}", numbered_with(3, &[(3, "three")])));
        h.app.refresh();
        h.settle("the moved comment", |app| app.handoff.drafts[0].place() == "one.txt, lines 2-3");
        h._repo.write("one.txt", "nothing\n");
        h.app.refresh();
        h.settle("the new diff", |app| app.loaded.as_ref().is_some_and(|l| l.diff.side_text(false, 1, 1) == "nothing"));
        assert_eq!(h.app.handoff.drafts.len(), 1);

        // Shift+C comments on everything.
        h.press_with(egui::Key::C, egui::Modifiers::SHIFT);
        assert_eq!(h.app.comment.take().unwrap().comment, Comment::default());
    }
}

#[test]
fn comparing_pictures() {
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 128]);
    let repo = TempRepo::new();
    repo.write("a.png", images::png(300, 200, red));
    repo.write("gone.png", images::png(16, 16, red));
    repo.write("text.txt", "one\n");
    repo.commit_all("init");
    repo.write("a.png", images::png(400, 100, blue));
    repo.write("broken.png", b"\0nothing");
    repo.write("new.png", images::png(3000, 10, blue));
    repo.write("text.txt", "two\n");
    repo.remove("gone.png");
    let mut h = Harness::open(repo);

    h.show("a.png");
    assert!(h.app.comparing_images());
    assert_eq!(h.app.loaded.as_ref().unwrap().language, "PNG");
    // `v` switches between the views of pictures, not those of text.
    h.press(egui::Key::V);
    assert_eq!((h.app.image_mode, h.app.view), (ImageMode::Slider, ViewMode::Unified));
    h.frame();
    h.drag(Pos2::new(800.0, 300.0), Pos2::new(700.0, 300.0));
    let left = h.app.image_split;
    assert!(left > 0.0 && left < 0.5, "{left}");
    h.drag(Pos2::new(700.0, 300.0), Pos2::new(1290.0, 300.0));
    assert_eq!(h.app.image_split, 1.0, "it stops at the edge");

    // With one version there is nothing to compare, and `v` is for text again.
    for path in ["gone.png", "new.png", "broken.png", "text.txt"] {
        h.show(path);
        assert!(!h.app.comparing_images(), "{path}");
        assert_eq!(h.app.textures.is_some(), ["gone.png", "new.png"].contains(&path), "{path}");
    }
    h.press(egui::Key::V);
    assert_eq!(h.app.view, ViewMode::Split);

    // The picture on screen changes: the new one is shown.
    h.show("a.png");
    h._repo.write("a.png", images::png(50, 60, red));
    h.app.refresh();
    h.settle("the new picture", |app| {
        let images = app.loaded.as_ref().and_then(|l| l.images.as_ref());
        images.and_then(|i| i.shown().last()).is_some_and(|p| p.width == 50)
    });
}
