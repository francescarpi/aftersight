//! File list: filter, scope tabs, review progress, the "to review" and "reviewed"
//! sections (each a folder tree) and the last commit. Or, reduced, a narrow strip with the
//! progress and one mark per file.

use eframe::egui::{
    self, Align, Align2, CornerRadius, Frame, Layout, Margin, Rect, RichText, Sense, Stroke, TextWrapMode, Ui, pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};

use crate::app::App;
use crate::git::{FileEntry, Kind, Scope, Stats};
use crate::icons::{self, Icon};
use crate::theme::{self, *};
use crate::widgets::{self, SHORTCUT_MOD};

enum TreeRow {
    Section { reviewed: bool, count: usize, collapsed: bool },
    /// Shown under an empty "to review" section.
    AllReviewed,
    /// `key` is unique per section, so a folder collapses in one section only.
    Folder { key: String, dir: String, collapsed: bool },
    File(FileRow),
}

struct FileRow {
    path: String,
    name: String,
    kind: Kind,
    stats: Option<Stats>,
    indent: bool,
    reviewed: bool,
    /// It was reviewed, then changed: needs another look.
    changed: bool,
}

pub const TODO_KEY: &str = "§todo";
pub const DONE_KEY: &str = "§done";

/// Width of the reduced sidebar.
const STRIP_W: f32 = 56.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    if !app.sidebar_open {
        strip(app, ui);
        return;
    }
    egui::Panel::left("sidebar")
        .resizable(true)
        .default_size(320.0)
        .size_range(240.0..=600.0)
        .frame(Frame::new().fill(pal().panel))
        .show(ui, |ui| {
            header(app, ui);
            footer(app, ui);
            tree(app, ui);
        });
}

fn header(app: &mut App, ui: &mut Ui) {
    egui::Panel::top("sidebar-header")
        .frame(Frame::new().inner_margin(Margin { left: 14, right: 14, top: 14, bottom: 10 }))
        .show(ui, |ui| {
            Frame::new()
                .fill(pal().bg)
                .stroke(Stroke::new(1.0, pal().border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
                        icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), Icon::Search, pal().faint);
                        let edit = egui::TextEdit::singleline(&mut app.filter)
                            .frame(Frame::NONE)
                            .hint_text(RichText::new("Filter files…").color(pal().faint))
                            .font(theme::ui_font(13.0))
                            .desired_width(ui.available_width() - 40.0);
                        let resp = ui.add(edit);
                        if app.focus_filter {
                            app.focus_filter = false;
                            resp.request_focus();
                        }
                        if resp.changed() {
                            app.filter_changed();
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            widgets::kbd(ui, &format!("{SHORTCUT_MOD}P"));
                        });
                    });
                });

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (scope, label) in [(Scope::All, "All"), (Scope::Staged, "Staged"), (Scope::Unstaged, "Unstaged")] {
                    if tab(ui, label, app.scope_count(scope), app.scope == scope).clicked() {
                        app.set_scope(scope);
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| toggle_button(app, ui));
            });
            let (done, total) = app.review_progress();
            if total > 0 {
                ui.add_space(12.0);
                review_progress(ui, done, total);
            }
        });
}

fn toggle_button(app: &mut App, ui: &mut Ui) {
    let tip = format!("{} the sidebar ({SHORTCUT_MOD}S)", if app.sidebar_open { "Reduce" } else { "Expand" });
    if widgets::icon_button(ui, Icon::Sidebar, &tip, true).clicked() {
        app.sidebar_open = !app.sidebar_open;
    }
}

/// The reduced sidebar: the progress as a ring, and a mark per file in the usual order.
fn strip(app: &mut App, ui: &mut Ui) {
    egui::Panel::left("sidebar-strip")
        .resizable(false)
        .exact_size(STRIP_W)
        .frame(Frame::new().fill(pal().panel))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.vertical_centered(|ui| {
                ui.add_space(14.0);
                toggle_button(app, ui);
                let (done, total) = app.review_progress();
                if total > 0 {
                    ui.add_space(14.0);
                    progress_ring(ui, done, total);
                }
                ui.add_space(12.0);
            });
            let top = ui.cursor().top();
            ui.painter().hline(ui.max_rect().x_range(), top, Stroke::new(1.0, pal().border));

            let files: Vec<FileRow> = app.visible_files().into_iter().map(|f| file_row_of(app, f)).collect();
            let mut clicked = None;
            // A new selection (`n`, `p`, `Space`) is brought into view.
            let shown = ui.scope_id().with("shown");
            let moved = ui.data(|d| d.get_temp::<Option<String>>(shown)) != Some(app.selected.clone());
            ui.data_mut(|d| d.insert_temp(shown, app.selected.clone()));
            // No room for a scroll bar: it would cover the marks.
            let area = egui::ScrollArea::vertical()
                .auto_shrink(false)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            area.show(ui, |ui| {
                ui.add_space(6.0);
                for (i, file) in files.iter().enumerate() {
                    if i > 0 && file.reviewed && !files[i - 1].reviewed {
                        let (gap, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
                        ui.painter().hline(gap.shrink2(vec2(16.0, 0.0)).x_range(), gap.center().y, Stroke::new(1.0, pal().border));
                    }
                    let selected = app.selected.as_ref() == Some(&file.path);
                    let resp = strip_row(ui, file, selected);
                    if selected && moved {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        clicked = Some(file.path.clone());
                    }
                }
                ui.add_space(8.0);
            });
            if let Some(path) = clicked {
                app.select(path);
            }
        });
}

/// A ring that fills up, with "3/7" under it.
fn progress_ring(ui: &mut Ui, done: usize, total: usize) {
    let (rect, resp) = ui.allocate_exact_size(vec2(STRIP_W, 58.0), Sense::hover());
    let (center, r) = (pos2(rect.center().x, rect.top() + 18.0), 16.0);
    let painter = ui.painter();
    painter.circle_stroke(center, r, Stroke::new(3.5, pal().stat_empty));
    if done == total {
        painter.circle_stroke(center, r, Stroke::new(3.5, pal().add));
        icons::paint(painter, Rect::from_center_size(center, vec2(16.0, 16.0)), Icon::Check, pal().add);
    } else {
        if done > 0 {
            let turn = std::f32::consts::TAU * done as f32 / total as f32;
            let arc = (0..=48).map(|i| center + r * egui::Vec2::angled(turn * i as f32 / 48.0 - std::f32::consts::FRAC_PI_2));
            painter.line(arc.collect(), Stroke::new(3.5, pal().add));
        }
        let pct = format!("{}%", done * 100 / total);
        painter.text(center, Align2::CENTER_CENTER, pct, theme::mono(9.0), pal().text);
    }
    let count = format!("{done}/{total}");
    painter.text(rect.center_bottom(), Align2::CENTER_BOTTOM, count, theme::mono(11.0), pal().muted);
    resp.on_hover_text(format!("{done} of {total} files reviewed"));
}

/// A file in the reduced sidebar: its badge, or a tick once reviewed.
fn strip_row(ui: &mut Ui, file: &FileRow, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let inner = rect.shrink2(vec2(8.0, 1.0));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(inner, CornerRadius::same(7), pal().selected);
        let bar = Rect::from_min_size(pos2(inner.left(), inner.top() + 6.0), vec2(3.0, inner.height() - 12.0));
        painter.rect_filled(bar, CornerRadius::same(2), pal().accent);
    } else if resp.hovered() {
        painter.rect_filled(inner, CornerRadius::same(7), pal().panel_2);
    }
    if file.reviewed {
        paint_check(painter, rect.center(), true, false);
    } else {
        widgets::paint_badge(painter, Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), file.kind);
    }
    if file.changed {
        painter.circle_filled(rect.center() + vec2(14.0, 0.0), 3.0, pal().modified);
    }
    let state = match (file.reviewed, file.changed) {
        (true, _) => "Reviewed",
        (_, true) => "Changed since you reviewed it",
        _ => "To review",
    };
    resp.on_hover_text(format!("{}\n{state}", file.path)).on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn tab(ui: &mut Ui, label: &str, count: usize, on: bool) -> egui::Response {
    let mut job = LayoutJob::default();
    job.append(
        label,
        0.0,
        TextFormat { font_id: theme::ui_font(12.5), color: if on { pal().text } else { pal().muted }, ..Default::default() },
    );
    job.append(
        &count.to_string(),
        5.0,
        TextFormat { font_id: theme::mono(11.0), color: pal().faint, ..Default::default() },
    );
    let galley = ui.painter().layout_job(job);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + vec2(18.0, 10.0), Sense::click());
    if on {
        ui.painter().rect_filled(rect, CornerRadius::same(6), pal().panel_2);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(6), pal().panel_2.gamma_multiply(0.6));
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, pal().text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// "3 of 7 reviewed" with a thin progress bar.
fn review_progress(ui: &mut Ui, done: usize, total: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    let painter = ui.painter();
    let label = if done == total { "All reviewed".to_string() } else { format!("{done} of {total} reviewed") };
    painter.text(rect.left_top(), Align2::LEFT_TOP, label, theme::ui_font(11.5), pal().muted);
    let pct = format!("{}%", done * 100 / total);
    painter.text(rect.right_top(), Align2::RIGHT_TOP, pct, theme::mono(11.0), if done == total { pal().add } else { pal().faint });
    let track = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 3.0), rect.right_bottom());
    painter.rect_filled(track, CornerRadius::same(2), pal().stat_empty);
    if done > 0 {
        let fill = Rect::from_min_size(track.min, vec2(track.width() * done as f32 / total as f32, track.height()));
        painter.rect_filled(fill, CornerRadius::same(2), pal().add);
    }
}

fn footer(app: &App, ui: &mut Ui) {
    let Some(head) = app.snapshot.as_ref().and_then(|s| s.head.clone()) else { return };
    egui::Panel::bottom("sidebar-footer")
        .frame(Frame::new().inner_margin(Margin::symmetric(14, 12)))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(RichText::new("LAST COMMIT").font(theme::ui_font(10.5)).color(pal().faint));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new(&head.hash).font(theme::mono(11.0)).color(pal().accent));
                // A truncated label already shows the full text on hover when it is cut off.
                ui.add(egui::Label::new(RichText::new(&head.subject).color(pal().text)).wrap_mode(TextWrapMode::Truncate));
            });
        });
}

fn file_row_of(app: &App, f: &FileEntry) -> FileRow {
    FileRow {
        path: f.path.clone(),
        name: f.file_name().to_string(),
        kind: f.kind(app.scope),
        stats: f.stats(app.scope),
        indent: !f.dir().is_empty(),
        reviewed: app.reviews.is_reviewed(f),
        changed: app.reviews.changed_since_review(f),
    }
}

fn build_rows(app: &App) -> Vec<TreeRow> {
    let files = app.visible_files();
    let (done, todo): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| app.reviews.is_reviewed(f));
    let mut rows = Vec::new();
    if todo.is_empty() && done.is_empty() {
        return rows;
    }

    for (reviewed, list, key) in [(false, &todo, TODO_KEY), (true, &done, DONE_KEY)] {
        if reviewed && list.is_empty() {
            continue;
        }
        let collapsed = app.collapsed_dirs.contains(key);
        rows.push(TreeRow::Section { reviewed, count: list.len(), collapsed });
        if collapsed {
            continue;
        }
        if list.is_empty() {
            rows.push(TreeRow::AllReviewed);
        }
        let mut current_dir: Option<&str> = None;
        for f in list {
            let dir = f.dir();
            let dir_key = format!("{key}:{dir}");
            let dir_collapsed = app.collapsed_dirs.contains(&dir_key);
            if !dir.is_empty() && current_dir != Some(dir) {
                rows.push(TreeRow::Folder { key: dir_key, dir: dir.to_string(), collapsed: dir_collapsed });
            }
            current_dir = Some(dir);
            if !dir.is_empty() && dir_collapsed {
                continue;
            }
            rows.push(TreeRow::File(file_row_of(app, f)));
        }
    }
    rows
}

fn tree(app: &mut App, ui: &mut Ui) {
    // Separator under the tabs.
    let top = ui.max_rect().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), top, Stroke::new(1.0, pal().border));

    let rows = build_rows(app);
    let mut clicked_file = None;
    let mut toggled_key = None;
    let mut toggled_review = None;
    let mut mark_all = false;

    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.add_space(6.0);
        if rows.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                let msg = if app.filter.is_empty() { "No changes here" } else { "Nothing matches the filter" };
                ui.label(RichText::new(msg).color(pal().muted));
            });
        }
        for row in &rows {
            match row {
                TreeRow::Section { reviewed, count, collapsed } => {
                    let (resp, check_clicked) = section_row(ui, *reviewed, *count, *collapsed);
                    if check_clicked {
                        mark_all = true;
                    } else if resp.clicked() {
                        toggled_key = Some(if *reviewed { DONE_KEY } else { TODO_KEY }.to_string());
                    }
                }
                TreeRow::AllReviewed => all_reviewed_row(ui),
                TreeRow::Folder { key, dir, collapsed } => {
                    if folder_row(ui, dir, *collapsed).clicked() {
                        toggled_key = Some(key.clone());
                    }
                }
                TreeRow::File(file) => {
                    let selected = app.selected.as_ref() == Some(&file.path);
                    let (resp, check_clicked) = file_row(ui, file, selected);
                    if check_clicked {
                        toggled_review = Some(file.path.clone());
                    } else if resp.on_hover_text(&file.path).clicked() {
                        clicked_file = Some(file.path.clone());
                    }
                }
            }
        }
        ui.add_space(8.0);
    });

    if let Some(key) = toggled_key {
        if !app.collapsed_dirs.remove(&key) {
            app.collapsed_dirs.insert(key);
        }
    }
    if mark_all {
        app.mark_all_reviewed();
    }
    if let Some(path) = toggled_review {
        app.toggle_reviewed(&path);
    }
    if let Some(path) = clicked_file {
        app.select(path);
    }
}

/// Returns the row's response and whether its check box, which marks every file, was clicked.
fn section_row(ui: &mut Ui, reviewed: bool, count: usize, collapsed: bool) -> (egui::Response, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    let inner = rect.shrink2(vec2(16.0, 0.0));
    let painter = ui.painter();
    let color = if resp.hovered() { pal().text } else { pal().muted };
    let icon = if collapsed { Icon::ChevronRight } else { Icon::ChevronDown };
    icons::paint(painter, Rect::from_center_size(pos2(inner.left() + 6.0, inner.center().y), vec2(12.0, 12.0)), icon, color);
    let title = if reviewed { "REVIEWED" } else { "TO REVIEW" };
    let r = painter.text(
        pos2(inner.left() + 18.0, inner.center().y),
        Align2::LEFT_CENTER,
        title,
        theme::ui_font(10.5),
        color,
    );
    painter.text(
        pos2(r.right() + 7.0, inner.center().y),
        Align2::LEFT_CENTER,
        count.to_string(),
        theme::mono(10.5),
        if reviewed { pal().add.gamma_multiply(0.8) } else { pal().faint },
    );
    let mut mark_all = false;
    if !reviewed && count > 0 {
        // In the column of the files' check boxes.
        let center = pos2(rect.right() - 24.0, rect.center().y);
        let check = ui.interact(Rect::from_center_size(center, vec2(24.0, 24.0)), ui.scope_id().with("review-all"), Sense::click());
        let check = check.on_hover_text("Mark all as reviewed (Shift+A)").on_hover_cursor(egui::CursorIcon::PointingHand);
        paint_check(ui.painter(), center, false, check.hovered());
        mark_all = check.clicked();
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), mark_all)
}

fn all_reviewed_row(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    let x = rect.left() + 34.0;
    paint_check(ui.painter(), pos2(x + 7.0, rect.center().y), true, false);
    ui.painter().text(
        pos2(x + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        "All files reviewed",
        theme::ui_font(12.5),
        pal().muted,
    );
}

fn folder_row(ui: &mut Ui, dir: &str, collapsed: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let inner = rect.shrink2(vec2(16.0, 0.0));
    let color = if resp.hovered() { pal().text } else { pal().muted };
    let icon = if collapsed { Icon::ChevronRight } else { Icon::ChevronDown };
    let x = inner.left() + 14.0;
    icons::paint(ui.painter(), Rect::from_center_size(pos2(x + 6.0, inner.center().y), vec2(12.0, 12.0)), icon, color);
    // Long folders lose their leading parts first, so the deepest ones stay readable.
    let trimmed = dir.trim_end_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();
    let (dirs, last) = parts.split_at(parts.len() - 1);
    let name = if dir.ends_with('/') { format!("{}/", last[0]) } else { last[0].to_owned() };
    let fmt = egui::TextFormat { font_id: theme::ui_font(12.0), color, ..Default::default() };
    let text_x = x + 18.0;
    let (galley, elided) = widgets::path_galley(ui, dirs, &name, "/", &fmt, &fmt, inner.right() - text_x);
    ui.painter().galley(pos2(text_x, inner.center().y - galley.size().y / 2.0), galley, color);
    let resp = if elided { resp.on_hover_text(dir) } else { resp };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Round check box: filled green with a tick when reviewed, an outline otherwise.
fn paint_check(painter: &egui::Painter, center: egui::Pos2, reviewed: bool, hovered: bool) {
    let r = 7.5;
    if reviewed {
        painter.circle_filled(center, r, if hovered { pal().add.gamma_multiply(0.85) } else { pal().add });
        icons::paint(painter, Rect::from_center_size(center, vec2(11.0, 11.0)), Icon::Check, pal().bg);
    } else {
        let color = if hovered { pal().muted } else { pal().faint };
        painter.circle_stroke(center, r - 0.5, Stroke::new(1.3, color));
        if hovered {
            icons::paint(painter, Rect::from_center_size(center, vec2(10.0, 10.0)), Icon::Check, pal().muted);
        }
    }
}

/// Returns the row's response and whether the review check box was clicked.
fn file_row(ui: &mut Ui, file: &FileRow, selected: bool) -> (egui::Response, bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return (resp, false);
    }
    let inner = rect.shrink2(vec2(8.0, 1.0));
    let cy = inner.center().y;

    // Review check box at the far right, with its own click area.
    let check_center = pos2(inner.right() - 16.0, cy);
    let check_rect = Rect::from_center_size(check_center, vec2(24.0, 24.0));
    let check = ui.interact(check_rect, ui.scope_id().with(("review", &file.path)), Sense::click());
    let tip = if file.reviewed { "Mark as not reviewed" } else { "Mark as reviewed (Space)" };
    let check = check.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);

    let painter = ui.painter();
    if selected {
        painter.rect_filled(inner, CornerRadius::same(7), pal().selected);
        let bar = Rect::from_min_size(pos2(inner.left(), inner.top() + 7.0), vec2(3.0, inner.height() - 14.0));
        painter.rect_filled(bar, CornerRadius::same(2), pal().accent);
    } else if resp.hovered() || check.hovered() {
        painter.rect_filled(inner, CornerRadius::same(7), pal().panel_2);
    }
    paint_check(painter, check_center, file.reviewed, check.hovered());

    // Aligned with the folder name (in a folder) or the folder chevron (at the root).
    let x0 = rect.left() + if file.indent { 40.0 } else { 22.0 };
    let dim = |c: egui::Color32| if file.reviewed { c.gamma_multiply(0.55) } else { c };
    let badge_rect = Rect::from_center_size(pos2(x0 + 9.0, cy), vec2(18.0, 18.0));
    widgets::paint_badge(painter, badge_rect, file.kind);
    if file.reviewed {
        painter.rect_filled(badge_rect, CornerRadius::same(5), pal().panel.gamma_multiply(0.5));
    }

    // Right side: "+a −d" and the bar, left of the check box.
    let stats_galley = painter.layout_job(widgets::stats_job(file.stats, 11.0));
    let bar_w = 5.0 * 6.5 - 1.5;
    let bar_x = check_center.x - 16.0 - bar_w;
    widgets::paint_stat_bar(painter, pos2(bar_x, cy), file.stats);
    let stats_x = bar_x - 8.0 - stats_galley.size().x;
    let stats_size = stats_galley.size();
    painter.galley(pos2(stats_x, cy - stats_size.y / 2.0), stats_galley, dim(pal().text));

    // File name, truncated with an ellipsis.
    let name_x = x0 + 28.0;
    let deleted = file.kind == Kind::Deleted;
    let mut job = LayoutJob::single_section(
        file.name.clone(),
        TextFormat {
            font_id: theme::ui_font(13.0),
            color: if deleted || file.reviewed { pal().muted } else { pal().text },
            strikethrough: if deleted { Stroke::new(1.0, pal().faint) } else { Stroke::NONE },
            ..Default::default()
        },
    );
    let dot_space = if file.changed { 14.0 } else { 0.0 };
    job.wrap = TextWrapping {
        max_width: (stats_x - 10.0 - name_x - dot_space).max(20.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = painter.layout_job(job);
    let size = galley.size();
    painter.galley(pos2(name_x, cy - size.y / 2.0), galley, pal().text);

    let mut resp = resp;
    if file.changed {
        let dot = pos2(name_x + size.x + 9.0, cy);
        painter.circle_filled(dot, 3.5, pal().modified);
        resp = resp.on_hover_text("Changed since you reviewed it");
    }
    (resp.on_hover_cursor(egui::CursorIcon::PointingHand), check.clicked())
}
