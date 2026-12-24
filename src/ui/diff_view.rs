//! The diff pane: file header, unified/split rows and the minimap.

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, Painter, Rect, RichText, Sense, Stroke, Ui,
    pos2, vec2,
};

use crate::app::{App, ScrollInfo, ViewMode};
use crate::diff::{EXPAND_STEP, Expand, FileDiff, Line, LineKind, Row};
use crate::handoff::{Comment, Lines};
use crate::icons::{self, Icon};
use crate::theme::{self, *};
use crate::widgets;
use std::sync::Arc;

/// Width of a line-number column and of the +/− column; they grow with the code size.
fn num_w() -> f32 {
    (52.0 * theme::code_px() / theme::DEFAULT_CODE_PX).round()
}

fn sign_w() -> f32 {
    (18.0 * theme::code_px() / theme::DEFAULT_CODE_PX).round()
}

/// Lines being picked by dragging over their numbers, on one side of the diff.
pub struct LineDrag {
    path: String,
    old: bool,
    from: u32,
    to: u32,
}

/// What the rows need to take comments on their lines.
struct LineComments {
    path: String,
    /// Drafts on lines of this file: the lines and the text.
    drafts: Vec<(Lines, String)>,
    drag: Option<LineDrag>,
    /// Lines to comment on, picked in this frame: old side, first, last.
    picked: Option<(bool, u32, u32)>,
}

impl LineComments {
    /// The comment controls of one line, over its row (or half row) `rect`: pressing its
    /// numbers, `nums` wide, comments on it, and dragging takes more lines.
    fn line(&mut self, ui: &Ui, rect: Rect, nums: f32, line: &Line, new_no: Option<u32>, salt: &str) {
        // Unchanged lines count as the new side in both halves: those are the numbers the
        // agent sees.
        let old = line.kind == LineKind::Del;
        let Some(no) = (if old { line.old_no } else { new_no }) else { return };
        let gutter = Rect::from_min_size(rect.min, vec2(nums + sign_w(), rect.height()));
        let resp = ui
            .interact(gutter, ui.scope_id().with(("comment", salt, old, no)), Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        if down && self.drag.is_none() && resp.is_pointer_button_down_on() {
            self.drag = Some(LineDrag { path: self.path.clone(), old, from: no, to: no });
        }
        if resp.clicked() {
            self.picked = Some((old, no, no));
        }
        let mut dragging = false;
        if let Some(d) = self.drag.as_mut().filter(|d| d.old == old) {
            if down && pointer.is_some_and(|p| rect.y_range().contains(p.y)) {
                d.to = no;
            }
            dragging = (d.from.min(d.to)..=d.from.max(d.to)).contains(&no);
        }

        let painter = ui.painter();
        let draft = self.drafts.iter().find(|(l, _)| l.covers(old, no, &line.text));
        if dragging || draft.is_some() {
            painter.rect_filled(rect, CornerRadius::ZERO, pal().accent.gamma_multiply(if dragging { 0.22 } else { 0.10 }));
        }
        let button = Rect::from_center_size(pos2(gutter.right() - sign_w() / 2.0, rect.center().y), vec2(17.0, 17.0));
        let badge = || painter.rect_filled(button, CornerRadius::same(5), pal().accent);
        // A range may end on a line where another one is still open.
        let ends = self.drafts.iter().find(|(l, _)| l.end == no && l.covers(old, no, &line.text));
        if let Some((_, text)) = ends {
            badge();
            icons::paint(painter, button.shrink(3.0), Icon::Comment, pal().on_accent);
            resp.on_hover_text(text);
        } else if self.drag.is_none() && ui.rect_contains_pointer(rect) {
            badge();
            let (c, stroke) = (button.center(), Stroke::new(1.5, pal().on_accent));
            painter.line_segment([c - vec2(4.0, 0.0), c + vec2(4.0, 0.0)], stroke);
            painter.line_segment([c - vec2(0.0, 4.0), c + vec2(0.0, 4.0)], stroke);
        }
    }

    /// After all the rows: the lines picked, if the mouse was released.
    fn finish(&mut self, ui: &Ui) -> Option<(bool, u32, u32)> {
        if !ui.input(|i| i.pointer.primary_down())
            && let Some(d) = self.drag.take()
        {
            return Some((d.old, d.from.min(d.to), d.from.max(d.to)));
        }
        self.picked
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if app.repo.is_none() {
        return welcome(app, ui);
    }
    let Some(snapshot) = &app.snapshot else {
        return loading(app, ui);
    };
    if snapshot.files.is_empty() {
        return empty_state(ui, Icon::Check, "No changes", "The working tree is clean.");
    }
    if app.selected_file().is_none() {
        return empty_state(ui, Icon::Search, "Select a file", "Pick a file from the list to see its diff.");
    }

    file_header(app, ui);

    let Some(loaded) = app.loaded.clone() else {
        return loading(app, ui);
    };
    if let Some(images) = &loaded.images {
        return super::image_view::show(app, ui, &loaded, images);
    }
    app.textures = None;
    if loaded.diff.binary {
        return empty_state(ui, Icon::Copy, "Binary file", "Its contents cannot be shown.");
    }
    if loaded.diff.hunks.is_empty() {
        return empty_state(ui, Icon::Check, "No content changes", "Only the mode or the name changed.");
    }

    let split = app.view == ViewMode::Split;
    let scroll = app.scroll;
    // The selection may have changed earlier in this frame (a click in the sidebar, the
    // Reviewed button): the rows must match the diff drawn below.
    app.update_layout();
    let layout = app.layout.clone();
    let mut jump = None;
    egui::Panel::right("minimap")
        .exact_size(14.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().fill(pal().panel))
        .show(ui, |ui| {
            jump = minimap(ui, &loaded.diff, &layout.rows, scroll);
        });
    if jump.is_some() {
        app.pending_scroll = jump;
    }

    let loaded = app.loaded.as_ref().expect("checked above");
    let rows = &layout.rows;
    let mut expand = None;
    let path = loaded.key.path.clone();
    let mut comments = LineComments {
        drafts: (app.handoff.drafts.iter().filter(|c| c.path == path))
            .filter_map(|c| Some((c.lines.clone()?, c.text.clone())))
            .collect(),
        drag: app.line_drag.take().filter(|d| d.path == path),
        picked: None,
        path,
    };
    let char_w = ui.painter().layout_no_wrap("0".into(), theme::code(12.5), pal().text).size().x;

    let mut area = egui::ScrollArea::both().id_salt(("diff", split)).auto_shrink(false);
    if let Some(y) = app.pending_scroll.take() {
        area = area.vertical_scroll_offset(y.max(0.0));
    }
    if let Some(x) = app.pending_hscroll.take() {
        area = area.horizontal_scroll_offset(x.max(0.0));
    }

    let out = area.show_rows(ui, theme::row_h(), rows.len(), |ui, range| {
        let view_w = ui.available_width();
        let code_w = loaded.diff.max_chars as f32 * char_w + 40.0;
        let width = if split {
            // Both halves share one horizontal offset: the content is as wide as the
            // view plus whatever the longest line overflows one half's code column.
            let code_view_w = view_w / 2.0 - num_w() - sign_w();
            view_w + (code_w - code_view_w).max(0.0)
        } else {
            view_w.max(num_w() * 2.0 + sign_w() + code_w)
        };
        for row in &rows[range] {
            let (rect, _) = ui.allocate_exact_size(vec2(width, theme::row_h()), Sense::hover());
            let painter = ui.painter();
            // In split view the row is painted over the visible part only (gutters stay
            // put) and just the code is shifted by the horizontal scroll.
            let scroll_x = (painter.clip_rect().left() - rect.left()).max(0.0);
            let visible = Rect::from_min_size(pos2(rect.left() + scroll_x, rect.top()), vec2(view_w, rect.height()));
            let bar = if split { visible } else { rect };
            match *row {
                Row::Gap => {}
                Row::Hunk(h) => {
                    hunk_header(ui.painter(), bar, &loaded.diff, h);
                    let n = loaded.diff.hunks.len();
                    expand = expand.or(fold_buttons(ui, bar, h, n, layout.hidden[h]));
                }
                Row::Fold(g) => {
                    fold_bar(ui.painter(), bar, layout.hidden[g]);
                    let n = loaded.diff.hunks.len();
                    expand = expand.or(fold_buttons(ui, bar, g, n, layout.hidden[g]));
                }
                Row::Line(h, l) => {
                    let line = &loaded.diff.hunks[h].lines[l];
                    unified_line(painter, rect, line, line.old_no, line.new_no);
                    comments.line(ui, rect, num_w() * 2.0, line, line.new_no, "");
                }
                Row::Source { old, new } => {
                    let line = &loaded.diff.source[new as usize - 1];
                    if split {
                        let (left, right, mid) = halves(visible);
                        split_side(painter, left, Some((line, Some(old))), scroll_x);
                        split_side(painter, right, Some((line, Some(new))), scroll_x);
                        painter.vline(mid, visible.y_range(), Stroke::new(1.0, pal().border));
                        comments.line(ui, left, num_w(), line, Some(new), "left");
                        comments.line(ui, right, num_w(), line, Some(new), "right");
                    } else {
                        unified_line(painter, rect, line, Some(old), Some(new));
                        comments.line(ui, rect, num_w() * 2.0, line, Some(new), "");
                    }
                }
                Row::Pair(old, new) => {
                    let (left, right, mid) = halves(visible);
                    let side = |i: Option<(usize, usize)>, old_side: bool| {
                        i.map(|i| {
                            let line = loaded.diff.line(i);
                            (line, if old_side { line.old_no } else { line.new_no })
                        })
                    };
                    split_side(painter, left, side(old, true), scroll_x);
                    split_side(painter, right, side(new, false), scroll_x);
                    painter.vline(mid, visible.y_range(), Stroke::new(1.0, pal().border));
                    for (half, i, salt) in [(left, old, "left"), (right, new, "right")] {
                        if let Some(line) = i.map(|i| loaded.diff.line(i)) {
                            comments.line(ui, half, num_w(), line, line.new_no, salt);
                        }
                    }
                }
            }
        }
    });
    let picked = comments.finish(ui);
    app.line_drag = comments.drag;
    if let Some((old, start, end)) = picked {
        app.comment_lines(old, start, end);
    }
    if let Some((g, how)) = expand {
        app.expand_fold(g, how);
    }
    let content_top = out.inner_rect.top() - out.state.clamped_offset().y;
    app.hovered_row = (ui.ctx().pointer_hover_pos())
        .filter(|p| out.inner_rect.contains(*p))
        .map(|p| ((p.y - content_top) / theme::row_h()) as usize)
        .filter(|row| *row < rows.len());
    app.scroll = ScrollInfo {
        offset: out.state.clamped_offset().y,
        viewport_h: out.inner_rect.height(),
        content_h: out.content_size.y,
        offset_x: out.state.clamped_offset().x,
        max_x: (out.content_size.x - out.inner_rect.width()).max(0.0),
    };
}

fn file_header(app: &mut App, ui: &mut Ui) {
    let Some(file) = app.selected_file().cloned() else { return };
    let reviewed = app.reviews.is_reviewed(&file);
    let changed = app.reviews.changed_since_review(&file);
    egui::Panel::top("file-header")
        .exact_size(50.0)
        .frame(Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(20, 0)))
        .show(ui, |ui| {
            // The controls on the right are laid out first, so a long path can never push
            // them out of the window: the path gets whatever width is left.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if widgets::review_toggle(ui, reviewed).clicked() {
                    app.toggle_reviewed(&file.path);
                }
                ui.add_space(6.0);
                if widgets::icon_button(ui, Icon::Copy, "Copy path", true).clicked() {
                    ui.ctx().copy_text(file.path.clone());
                }
                let on_file = Comment { path: file.path.clone(), ..Default::default() };
                let draft = app.handoff.draft(&on_file).map(|c| c.text.clone());
                let tip = draft.as_deref().unwrap_or("Request changes in this file (c)");
                let comment = widgets::icon_button(ui, Icon::Comment, tip, true);
                if draft.is_some() {
                    // There is a comment on this file.
                    ui.painter().circle_filled(comment.rect.right_top() + vec2(-3.0, 3.0), 4.0, pal().accent);
                }
                if comment.clicked() {
                    app.edit_comment(on_file);
                }
                ui.add_space(16.0);

                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    widgets::badge(ui, file.kind(app.scope));

                    let stats = ui.painter().layout_job(widgets::stats_job(file.stats(app.scope), 12.0));
                    // The "changed since review" chip shrinks to a dot when it would cut the
                    // file name.
                    let name_w = ui.painter().layout_no_wrap(format!("… / {}", file.file_name()), theme::mono(13.0), pal().text).size().x;
                    let room = ui.available_width() - stats.size().x - 12.0;
                    let compact_pill = changed && name_w + changed_pill_width(ui) + 12.0 > room;
                    let pill_w = match (changed, compact_pill) {
                        (false, _) => 0.0,
                        (true, true) => PILL_DOT + 12.0,
                        (true, false) => changed_pill_width(ui) + 12.0,
                    };
                    let orig = file.orig_path.as_ref().map(|o| {
                        ui.painter().layout_no_wrap(format!("← {o}"), theme::mono(12.0), pal().muted)
                    });
                    let mut path_w = ui.available_width() - stats.size().x - 12.0 - pill_w;

                    // The old name of a renamed file only shows when everything fits.
                    let orig = orig.filter(|o| {
                        let fits = full_path_width(ui, &file.path) + o.size().x + 12.0 <= path_w;
                        if fits {
                            path_w -= o.size().x + 12.0;
                        }
                        fits
                    });

                    let dir = file.dir().trim_end_matches('/');
                    let dirs: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
                    let fmt = |color| egui::TextFormat { font_id: theme::mono(13.0), color, ..Default::default() };
                    let name_fmt = fmt(pal().text);
                    let (galley, elided) =
                        widgets::path_galley(ui, &dirs, file.file_name(), " / ", &fmt(pal().muted), &name_fmt, path_w);
                    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::hover());
                    ui.painter().galley(rect.min, galley, pal().text);
                    if elided || file.orig_path.is_some() && orig.is_none() {
                        let mut tip = file.path.clone();
                        if let Some(o) = &file.orig_path {
                            tip.push_str(&format!("\nRenamed from {o}"));
                        }
                        resp.on_hover_text(tip);
                    }

                    if let Some(orig) = orig {
                        let (rect, _) = ui.allocate_exact_size(orig.size(), Sense::hover());
                        ui.painter().galley(rect.min, orig, pal().muted);
                    }
                    let (rect, _) = ui.allocate_exact_size(stats.size(), Sense::hover());
                    ui.painter().galley(rect.min, stats, pal().text);
                    if changed {
                        changed_pill(ui, compact_pill);
                    }
                });
            });
        });
}

/// Width of `path` in the header font, with " / " between folders.
fn full_path_width(ui: &Ui, path: &str) -> f32 {
    let text = path.replace('/', " / ");
    ui.painter().layout_no_wrap(text, theme::mono(13.0), pal().text).size().x
}

const PILL_TEXT: &str = "changed since review";
const PILL_PAD: f32 = 6.0;
/// Diameter of the compact "changed since review" dot.
const PILL_DOT: f32 = 8.0;

fn changed_pill_galley(ui: &Ui) -> Arc<egui::Galley> {
    ui.painter().layout_no_wrap(PILL_TEXT.to_owned(), theme::ui_font(10.5), pal().modified)
}

fn changed_pill_width(ui: &Ui) -> f32 {
    changed_pill_galley(ui).size().x + 2.0 * PILL_PAD
}

/// Small amber "changed since review" chip, or just an amber dot when `compact`.
fn changed_pill(ui: &mut Ui, compact: bool) {
    let resp = if compact {
        let (rect, resp) = ui.allocate_exact_size(vec2(PILL_DOT, PILL_DOT), Sense::hover());
        ui.painter().circle_filled(rect.center(), PILL_DOT / 2.0, pal().modified);
        resp
    } else {
        let galley = changed_pill_galley(ui);
        let size = vec2(galley.size().x + 2.0 * PILL_PAD, galley.size().y + 2.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(rect, CornerRadius::same((size.y / 2.0) as u8), pal().modified.gamma_multiply(0.14));
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, pal().modified);
        resp
    };
    let tip = if compact { "Changed since review: you marked this file as reviewed, but it has changed since." } else { "You marked this file as reviewed, but it has changed since." };
    resp.on_hover_text(tip);
}

fn hunk_header(painter: &Painter, rect: Rect, diff: &FileDiff, h: usize) {
    let hunk = &diff.hunks[h];
    painter.rect_filled(rect, CornerRadius::ZERO, pal().hunk_bg);
    painter.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, pal().hunk_line));
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, pal().hunk_line));
    let font = theme::code(12.0);
    let header = format!("@@ −{} +{} @@", hunk.old_start, hunk.new_start);
    let r = painter.text(
        pos2(rect.left() + num_w() * 2.0 + sign_w(), rect.center().y),
        Align2::LEFT_CENTER,
        header,
        font.clone(),
        pal().hunk_text,
    );
    if !hunk.context.is_empty() {
        painter.text(pos2(r.right() + 12.0, rect.center().y), Align2::LEFT_CENTER, &hunk.context, font, pal().muted);
    }
}

struct LineStyle {
    bg: Color32,
    gutter: Color32,
    number: Color32,
    sign: &'static str,
    sign_color: Color32,
}

fn line_style(kind: LineKind) -> LineStyle {
    match kind {
        LineKind::Add => LineStyle { bg: pal().add_bg, gutter: pal().add_gutter, number: pal().add_num, sign: "+", sign_color: pal().add },
        LineKind::Del => LineStyle { bg: pal().del_bg, gutter: pal().del_gutter, number: pal().del_num, sign: "−", sign_color: pal().del },
        LineKind::Context => LineStyle {
            bg: Color32::TRANSPARENT,
            gutter: Color32::TRANSPARENT,
            number: pal().faint,
            sign: "",
            sign_color: pal().faint,
        },
    }
}

fn number(painter: &Painter, right_x: f32, cy: f32, n: Option<u32>, color: Color32) {
    if let Some(n) = n {
        painter.text(pos2(right_x - 12.0, cy), Align2::RIGHT_CENTER, n.to_string(), theme::code(12.0), color);
    }
}

fn code(painter: &Painter, x: f32, cy: f32, line: &Line) {
    let galley = painter.layout_job(line.job.clone());
    let y = cy - galley.size().y / 2.0;
    painter.galley(pos2(x, y), galley, pal().text);
}

/// Left and right halves of a split row, and the x of the line between them.
fn halves(visible: Rect) -> (Rect, Rect, f32) {
    let mid = visible.center().x;
    (Rect::from_min_max(visible.min, pos2(mid, visible.max.y)), Rect::from_min_max(pos2(mid, visible.min.y), visible.max), mid)
}

/// The bar after the last hunk while unchanged lines below it are hidden.
fn fold_bar(painter: &Painter, rect: Rect, hidden: u32) {
    painter.rect_filled(rect, CornerRadius::ZERO, pal().hunk_bg);
    painter.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, pal().hunk_line));
    painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, pal().hunk_line));
    let word = if hidden == 1 { "line" } else { "lines" };
    painter.text(
        pos2(rect.left() + num_w() * 2.0 + sign_w(), rect.center().y),
        Align2::LEFT_CENTER,
        format!("{hidden} more {word}"),
        theme::code(12.0),
        pal().muted,
    );
}

/// Expand buttons in the gutter of a hunk header (fold `g` is the one above hunk `g`) or
/// of the bar after the last hunk (`g == hunks`). Returns the button clicked.
fn fold_buttons(ui: &mut Ui, rect: Rect, g: usize, hunks: usize, hidden: u32) -> Option<(usize, Expand)> {
    let gutter = Rect::from_min_size(rect.min, vec2(num_w() * 2.0, rect.height()));
    if hidden == 0 {
        ui.painter().text(gutter.center(), Align2::CENTER_CENTER, "⋯", theme::code(12.0), pal().faint);
        return None;
    }
    // Small folds open in one go. Otherwise: lines above the hunk (up), lines below the
    // previous hunk (down); the first fold has only "up", the last only "down".
    let buttons: &[(Expand, Icon, &str)] = if hidden <= EXPAND_STEP {
        &[(Expand::All, Icon::Expand, "Show all")]
    } else if g == 0 {
        &[(Expand::Up, Icon::ChevronUp, "Show more above")]
    } else if g == hunks {
        &[(Expand::Down, Icon::ChevronDown, "Show more below")]
    } else {
        &[(Expand::Up, Icon::ChevronUp, "Show more above"), (Expand::Down, Icon::ChevronDown, "Show more below")]
    };
    let w = gutter.width() / buttons.len() as f32;
    let mut clicked = None;
    for (i, &(how, icon, tip)) in buttons.iter().enumerate() {
        let r = Rect::from_min_size(pos2(gutter.left() + i as f32 * w, gutter.top()), vec2(w, gutter.height())).shrink(1.0);
        let resp = ui
            .interact(r, ui.scope_id().with(("fold", g, i)), Sense::click())
            .on_hover_text(format!("{tip} ({} lines hidden)", hidden))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color = if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(4), pal().accent.gamma_multiply(0.25));
            pal().text
        } else {
            pal().muted
        };
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(13.0, 13.0)), icon, color);
        if resp.clicked() {
            clicked = Some((g, how));
        }
    }
    clicked
}

fn unified_line(painter: &Painter, rect: Rect, line: &Line, old_no: Option<u32>, new_no: Option<u32>) {
    let s = line_style(line.kind);
    let cy = rect.center().y;
    painter.rect_filled(rect, CornerRadius::ZERO, s.bg);
    let gutter = Rect::from_min_size(rect.min, vec2(num_w() * 2.0, rect.height()));
    painter.rect_filled(gutter, CornerRadius::ZERO, s.gutter);
    number(painter, rect.left() + num_w(), cy, old_no, s.number);
    number(painter, rect.left() + num_w() * 2.0, cy, new_no, s.number);
    painter.text(pos2(rect.left() + num_w() * 2.0 + 2.0, cy), Align2::LEFT_CENTER, s.sign, theme::code(12.5), s.sign_color);
    code(painter, rect.left() + num_w() * 2.0 + sign_w(), cy, line);
}

/// One half of a split row. `scroll_x` shifts the code left; the gutter does not move.
/// `line` comes with the number to show on this side.
fn split_side(painter: &Painter, rect: Rect, line: Option<(&Line, Option<u32>)>, scroll_x: f32) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let Some((line, n)) = line else {
        painter.rect_filled(rect, CornerRadius::ZERO, pal().tint(4));
        return;
    };
    let s = line_style(line.kind);
    let cy = rect.center().y;
    painter.rect_filled(rect, CornerRadius::ZERO, s.bg);
    painter.rect_filled(Rect::from_min_size(rect.min, vec2(num_w(), rect.height())), CornerRadius::ZERO, s.gutter);
    number(&painter, rect.left() + num_w(), cy, n, s.number);
    painter.text(pos2(rect.left() + num_w() + 2.0, cy), Align2::LEFT_CENTER, s.sign, theme::code(12.5), s.sign_color);
    let code_x = rect.left() + num_w() + sign_w();
    let code_clip = Rect::from_min_max(pos2(code_x, rect.top()), rect.max);
    let code_painter = painter.with_clip_rect(code_clip.intersect(painter.clip_rect()));
    code(&code_painter, code_x - scroll_x, cy, line);
}

/// Overview of all changes; click or drag to scroll. Returns a new scroll offset.
fn minimap(ui: &mut Ui, diff: &FileDiff, rows: &[Row], scroll: ScrollInfo) -> Option<f32> {
    let rect = ui.max_rect();
    let painter = ui.painter();
    painter.vline(rect.left(), rect.y_range(), Stroke::new(1.0, pal().border));
    if rows.is_empty() {
        return None;
    }
    let n = rows.len() as f32;
    let row_h = rect.height() / n;
    let y_of = |i: usize| rect.top() + i as f32 * row_h;

    let marker = |r: &Row| -> (bool, bool) {
        let is = |i: Option<(usize, usize)>, k: LineKind| i.is_some_and(|i| diff.line(i).kind == k);
        match *r {
            Row::Line(h, l) => {
                let k = diff.hunks[h].lines[l].kind;
                (k == LineKind::Del, k == LineKind::Add)
            }
            Row::Pair(a, b) => (is(a, LineKind::Del), is(b, LineKind::Add)),
            _ => (false, false),
        }
    };

    // Merge consecutive rows with the same marker into one rectangle.
    let mut i = 0;
    while i < rows.len() {
        let m = marker(&rows[i]);
        let start = i;
        while i < rows.len() && marker(&rows[i]) == m {
            i += 1;
        }
        let (del, add) = m;
        if !del && !add {
            continue;
        }
        let y0 = y_of(start);
        let y1 = y_of(i).max(y0 + 2.0);
        let x = rect.x_range();
        let full = Rect::from_x_y_ranges(x.min + 3.0..=x.max - 3.0, y0..=y1);
        let radius = CornerRadius::same(1);
        match (del, add) {
            (true, true) => {
                let (l, r) = full.split_left_right_at_fraction(0.5);
                painter.rect_filled(l, radius, pal().del.gamma_multiply(0.8));
                painter.rect_filled(r, radius, pal().add.gamma_multiply(0.8));
            }
            (true, false) => {
                painter.rect_filled(full, radius, pal().del.gamma_multiply(0.8));
            }
            _ => {
                painter.rect_filled(full, radius, pal().add.gamma_multiply(0.8));
            }
        }
    }

    // Visible part of the document.
    if scroll.content_h > scroll.viewport_h && scroll.content_h > 0.0 {
        let top = rect.top() + scroll.offset / scroll.content_h * rect.height();
        let h = scroll.viewport_h / scroll.content_h * rect.height();
        let view = Rect::from_x_y_ranges(rect.x_range(), top..=top + h);
        painter.rect_filled(view, CornerRadius::ZERO, pal().tint(10));
        painter.hline(view.x_range(), view.top(), Stroke::new(1.0, pal().tint(22)));
        painter.hline(view.x_range(), view.bottom(), Stroke::new(1.0, pal().tint(22)));
    }

    let resp = ui.interact(rect, ui.scope_id().with("minimap"), Sense::click_and_drag());
    if (resp.clicked() || resp.dragged()) && scroll.content_h > 0.0 {
        let pos = resp.interact_pointer_pos()?;
        let frac = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        return Some(frac * scroll.content_h - scroll.viewport_h / 2.0);
    }
    None
}

/// Shown while the background thread works; only after a short delay so that
/// fast loads don't flash.
fn loading(app: &App, ui: &mut Ui) {
    const DELAY: std::time::Duration = std::time::Duration::from_millis(150);
    if app.selected_at.elapsed() < DELAY {
        ui.ctx().request_repaint_after(DELAY);
        return;
    }
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.45).max(20.0));
        ui.label(RichText::new("Loading…").color(pal().muted));
    });
}

fn empty_state(ui: &mut Ui, icon: Icon, title: &str, subtitle: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.38).max(20.0));
        let (r, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
        ui.painter().rect(r, CornerRadius::same(12), pal().panel, Stroke::new(1.0, pal().border), egui::StrokeKind::Inside);
        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(20.0, 20.0)), icon, pal().muted);
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(theme::ui_font(15.0)).color(pal().text));
        ui.add_space(6.0);
        ui.label(RichText::new(subtitle).color(pal().muted));
    });
}

fn welcome(app: &mut App, ui: &mut Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.32).max(20.0));
        super::logo(ui, 56.0);
        ui.add_space(18.0);
        ui.label(RichText::new("Open a git repository").font(theme::ui_font(20.0)).color(pal().text));
        ui.add_space(8.0);
        ui.label(RichText::new("or pass its path on start:  aftersight <path>").font(theme::mono(12.0)).color(pal().muted));
        ui.add_space(20.0);
        let shortcut = format!("{}O", widgets::SHORTCUT_MOD);
        if widgets::button(ui, Some(Icon::Folder), "Open repo", Some(&shortcut), true).clicked() {
            app.pick_folder();
        }
    });
}
