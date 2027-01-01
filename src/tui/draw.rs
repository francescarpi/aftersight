//! Drawing of the terminal version: top bar, agent bar, file list, diff, status bar and the
//! comment panels, with the colors of the app's theme.

use std::time::Duration;

use eframe::egui::Color32;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use super::{ListRow, Tui};
use crate::app::ViewMode;
use crate::diff::{self, LineKind, Row};
use crate::git::{FileEntry, Scope};
use crate::handoff::Lines;
use crate::images::Images;
use crate::theme::{self, pal};
use crate::update::{self, State};

/// The selected diff shows "Loading…" only after this long, to avoid flicker.
const LOADING_AFTER: Duration = Duration::from_millis(150);
/// Lines of code quoted in the comment panel.
const MAX_QUOTE: usize = 8;
/// Rows of the comment's text box.
const TEXT_ROWS: usize = 6;

/// A theme color for the terminal; translucent ones are blended over the background.
fn c(color: Color32) -> Color {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    if a == 255 {
        return Color::Rgb(r, g, b);
    }
    let [br, bg, bb, _] = pal().bg.to_srgba_unmultiplied();
    let mix = |x: u8, y: u8| ((x as u32 * a as u32 + y as u32 * (255 - a as u32)) / 255) as u8;
    Color::Rgb(mix(r, br), mix(g, bg), mix(b, bb))
}

fn fg(color: Color32) -> Style {
    Style::new().fg(c(color))
}

pub fn frame(tui: &mut Tui, f: &mut Frame) {
    let p = pal();
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(c(p.bg)).fg(c(p.text))), area);
    let bar = crate::ui::handoff::bar_text(&tui.app);
    let notice = update_notice(&tui.updates.state);
    let [top, update, agent, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(notice.is_some().into()),
        Constraint::Length(bar.is_some().into()),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(area);
    top_bar(tui, f, top);
    if let Some((text, key)) = notice {
        update_bar(f, update, text, key);
    }
    tui.end_area = Rect::default();
    if let Some((title, detail)) = bar {
        agent_bar(tui, f, agent, title, detail);
    }
    let side_w = if tui.app.sidebar_open { sidebar_width(tui, body.width) } else { strip_width(tui) };
    let [side, sep, main] =
        Layout::horizontal([Constraint::Length(side_w), Constraint::Length(1), Constraint::Fill(1)]).areas(body);
    tui.separator = sep;
    let edge = if tui.resizing { p.accent } else { p.border };
    let line: Vec<Line> = (0..sep.height).map(|_| Line::styled("│", fg(edge))).collect();
    f.render_widget(Paragraph::new(line), sep);
    if tui.app.sidebar_open {
        sidebar(tui, f, side);
    } else {
        strip(tui, f, side);
    }
    diff_pane(tui, f, main);
    status_bar(tui, f, status);
    if tui.app.comment.is_some() {
        comment_panel(tui, f, area);
    } else if let Some(i) = tui.list {
        drafts_panel(tui, f, area, i);
    } else if tui.help.is_some() {
        help_panel(tui, f, area);
    } else if let Some(picker) = &tui.themes {
        themes_panel(f, area, picker.selected);
    }
}

/// An agent is waiting, or there are comments for one.
/// What the update bar says, and what `U` does then; `None` hides it.
fn update_notice(state: &State) -> Option<(String, Option<&'static str>)> {
    Some(match state {
        State::Available(r) => (format!("AfterSight {} is out", r.version), Some("download it")),
        State::Downloading(r) => (format!("Downloading AfterSight {}…", r.version), None),
        State::Ready(r) => (format!("AfterSight {} is ready", r.version), Some("restart with it")),
        State::Installing(r) | State::Installed(r) => (format!("Installing AfterSight {}…", r.version), None),
        State::Failed(e, release) => (format!("Could not update: {e}"), Some(if release.is_some() { "try again" } else { "look again" })),
        State::Updated => (format!("Updated to AfterSight {}", update::CURRENT), None),
        State::Idle | State::Checking | State::UpToDate => return None,
    })
}

fn update_bar(f: &mut Frame, area: Rect, text: String, key: Option<&str>) {
    let p = pal();
    f.render_widget(Block::new().style(Style::new().bg(c(p.add.gamma_multiply(0.18)))), area);
    let left = Line::from(vec![Span::styled(" ↑ ", fg(p.add)), Span::styled(text, fg(p.text).add_modifier(Modifier::BOLD))]);
    let right = key.map_or_else(Line::default, |what| {
        Line::from(vec![Span::styled("U", fg(p.text)), Span::styled(format!(" {what} "), fg(p.muted))])
    });
    left_and_right(f, area, left, right);
}

fn agent_bar(tui: &mut Tui, f: &mut Frame, area: Rect, title: String, detail: String) {
    let p = pal();
    f.render_widget(Block::new().style(Style::new().bg(c(p.accent.gamma_multiply(0.18)))), area);
    let left = Line::from(vec![
        Span::styled(" ● ", fg(p.accent)),
        Span::styled(title, fg(p.text).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {detail}"), fg(p.muted)),
    ]);
    let n = tui.app.handoff.drafts.len();
    let mut right = vec![Span::styled("C", fg(p.text)), Span::styled(" comment on all ", fg(p.muted))];
    if n > 0 {
        right.extend([
            Span::styled(" L", fg(p.text)),
            Span::styled(format!(" {} ", crate::ui::handoff::comments(n)), fg(p.muted)),
        ]);
    }
    // Like a button; faint while there is nothing to tell the agent.
    let end = " F close and notify agent ";
    let style = if tui.app.can_end_review() {
        Style::new().bg(c(p.accent)).fg(c(p.on_accent)).add_modifier(Modifier::BOLD)
    } else {
        fg(p.faint)
    };
    right.extend([Span::raw(" "), Span::styled(end, style)]);
    let width = (end.width() as u16).min(area.width);
    tui.end_area = Rect { x: area.right() - width, width, ..area };
    left_and_right(f, area, left, Line::from(right));
}

fn top_bar(tui: &Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let app = &tui.app;
    f.render_widget(Block::new().style(Style::new().bg(c(p.panel))), area);
    let mut spans = vec![Span::styled(" ◉ AfterSight ", fg(p.accent).add_modifier(Modifier::BOLD))];
    if let Some(root) = &app.repo {
        let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        spans.push(Span::styled(format!(" {name}"), Style::new().add_modifier(Modifier::BOLD)));
    }
    if let Some(snap) = &app.snapshot {
        spans.push(Span::styled(format!("  ⎇ {}", snap.branch), fg(p.muted)));
    }
    spans.push(Span::raw("   "));
    for (i, (scope, label)) in [(Scope::All, "All"), (Scope::Staged, "Staged"), (Scope::Unstaged, "Unstaged")]
        .into_iter()
        .enumerate()
    {
        let text = format!(" {} {label} {} ", i + 1, app.scope_count(scope));
        let style = if app.scope == scope {
            Style::new().fg(c(p.text)).bg(c(p.seg_on)).add_modifier(Modifier::BOLD)
        } else {
            fg(p.muted)
        };
        spans.push(Span::styled(text, style));
    }
    let (files, totals) = app.scope_totals();
    let right = Line::from(vec![
        Span::styled(format!("{files} files  "), fg(p.muted)),
        Span::styled(format!("+{}", totals.added), fg(p.add)),
        Span::raw(" "),
        Span::styled(format!("−{} ", totals.deleted), fg(p.del)),
    ]);
    left_and_right(f, area, Line::from(spans), right);
}

/// `left` at the start of `area` and `right` at its end, only if there is room for both.
fn left_and_right(f: &mut Frame, area: Rect, left: Line, right: Line) {
    let (lw, rw) = (left.width() as u16, right.width() as u16);
    f.render_widget(Paragraph::new(left), area);
    if lw + 1 + rw <= area.width {
        f.render_widget(Paragraph::new(right).alignment(Alignment::Right), area);
    }
}

/// `path` cut to `width` characters by dropping its start.
fn tail(path: &str, width: usize) -> String {
    let n = path.chars().count();
    if n <= width {
        return path.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let rest: String = path.chars().skip(n - width + 1).collect();
    format!("…{rest}")
}

fn stats_text(file: &FileEntry, scope: Scope) -> (String, String) {
    match file.stats(scope) {
        Some(s) => (format!("+{}", s.added), format!("−{}", s.deleted)),
        None => (String::new(), "bin".to_owned()),
    }
}

fn file_row(tui: &Tui, file: &FileEntry, width: usize, indent: usize) -> Line<'static> {
    let p = pal();
    let app = &tui.app;
    let (letter_fg, _) = theme::status_colors(file.kind(app.scope));
    let (mark, mark_style) = if app.reviews.is_reviewed(file) {
        ("✓", fg(p.add))
    } else if app.reviews.changed_since_review(file) {
        ("●", fg(p.modified))
    } else {
        (" ", Style::new())
    };
    let (added, deleted) = stats_text(file, app.scope);
    let stats_w = added.chars().count() + deleted.chars().count() + 2;
    let fixed = 5 + indent + stats_w;
    let name = tail(file.file_name(), width.saturating_sub(fixed));
    let pad = width.saturating_sub(fixed + name.width());
    let mut line = Line::from(vec![
        Span::raw(" ".repeat(indent + 1)),
        Span::styled(file.kind(app.scope).letter(), fg(letter_fg).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
        Span::styled(mark, mark_style),
        Span::raw(" "),
        Span::styled(name, fg(p.text)),
        Span::raw(" ".repeat(pad + 1)),
        Span::styled(added, fg(p.add)),
        Span::raw(" "),
        Span::styled(deleted, fg(p.del)),
    ]);
    if app.selected.as_deref() == Some(&file.path) {
        line = line.style(Style::new().bg(c(p.selected)));
    }
    line
}

/// The progress of the reduced sidebar: reviewed and total in the scope.
fn progress_text(tui: &Tui) -> String {
    let (done, total) = tui.app.review_progress();
    format!("{done}/{total}")
}

/// The narrowest the whole sidebar gets when dragging its edge; the widest is half the screen.
pub const SIDEBAR_MIN: u16 = 20;

/// Columns of the whole sidebar: the ones chosen by dragging its edge, within its limits, or
/// else a quarter of the screen.
fn sidebar_width(tui: &Tui, width: u16) -> u16 {
    let max = (width / 2).max(SIDEBAR_MIN);
    match tui.sidebar_width {
        Some(chosen) => chosen.clamp(SIDEBAR_MIN, max),
        None => (width / 4).clamp(24, 48).min(width / 2),
    }
}

fn strip_width(tui: &Tui) -> u16 {
    (progress_text(tui).width() as u16 + 2).max(7)
}

/// The reduced sidebar (`s`): the progress, then a mark per file in the order `n` / `p`
/// follow (its status letter while to review, a tick once reviewed).
fn strip(tui: &mut Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let width = area.width as usize;
    let [head, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(area);
    let (done, total) = tui.app.review_progress();
    let complete = done == total && total > 0;
    let bar_w = width.saturating_sub(2);
    let filled = (bar_w * done).checked_div(total).unwrap_or(0);
    let header = vec![
        Line::styled(format!(" {}", progress_text(tui)), fg(if complete { p.add } else { p.text }).add_modifier(Modifier::BOLD)),
        Line::from(vec![
            Span::raw(" "),
            Span::styled("━".repeat(filled), fg(if complete { p.add } else { p.accent })),
            Span::styled("━".repeat(bar_w - filled), fg(p.border)),
        ]),
    ];
    f.render_widget(Paragraph::new(header), head);
    tui.list_area = list;

    let files = tui.app.visible_files();
    let rows: Vec<(Line, ListRow)> = files
        .iter()
        .map(|file| {
            let (mark, style) = if tui.app.reviews.is_reviewed(file) {
                ("✓".to_owned(), fg(p.add))
            } else if tui.app.reviews.changed_since_review(file) {
                ("●".to_owned(), fg(p.modified))
            } else {
                let (color, _) = theme::status_colors(file.kind(tui.app.scope));
                (file.kind(tui.app.scope).letter().to_owned(), fg(color).add_modifier(Modifier::BOLD))
            };
            let selected = tui.app.selected.as_ref() == Some(&file.path);
            let line = Line::from(vec![
                Span::styled(if selected { "▌" } else { " " }, fg(p.accent)),
                Span::styled(format!("{mark:^w$}", w = width.saturating_sub(2)), style),
            ]);
            let line = if selected { line.style(Style::new().bg(c(p.selected))) } else { line };
            (line, ListRow::File(file.path.clone()))
        })
        .collect();

    let height = list.height as usize;
    if let Some(i) = rows.iter().position(|(_, r)| matches!(r, ListRow::File(p) if Some(p) == tui.app.selected.as_ref())) {
        if i < tui.list_offset {
            tui.list_offset = i;
        } else if i >= tui.list_offset + height {
            tui.list_offset = i + 1 - height;
        }
    }
    tui.list_offset = tui.list_offset.min(rows.len().saturating_sub(height));
    let shown: Vec<(Line, ListRow)> = rows.into_iter().skip(tui.list_offset).take(height).collect();
    tui.list_rows = shown.iter().map(|(_, r)| r.clone()).collect();
    f.render_widget(Paragraph::new(shown.into_iter().map(|(l, _)| l).collect::<Vec<_>>()), list);
}

fn sidebar(tui: &mut Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let width = area.width as usize;
    let [head, list] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(area);

    let (done, total) = tui.app.review_progress();
    let bar_w = width.saturating_sub(2);
    let filled = (bar_w * done).checked_div(total).unwrap_or(0);
    let header = vec![
        Line::from(vec![
            Span::styled(" REVIEW", fg(p.faint).add_modifier(Modifier::BOLD)),
            Span::styled(format!("  {done} of {total} reviewed"), fg(p.muted)),
        ]),
        Line::from(vec![
            Span::raw(" "),
            Span::styled("━".repeat(filled), fg(if done == total && total > 0 { p.add } else { p.accent })),
            Span::styled("━".repeat(bar_w - filled), fg(p.border)),
        ]),
        filter_line(tui, width),
    ];
    f.render_widget(Paragraph::new(header), head);

    let message = |text: &str| Paragraph::new(Line::styled(format!(" {text}"), fg(p.muted)));
    if tui.app.snapshot.is_none() {
        f.render_widget(message("Loading…"), list);
        return;
    }
    let files = tui.app.visible_files();
    if files.is_empty() {
        f.render_widget(message(if tui.app.filter.is_empty() { "No changes" } else { "No files match" }), list);
        tui.list_rows.clear();
        tui.list_area = list;
        return;
    }

    // As in the window: sections (still to review, then reviewed; the order `n` / `p` follow),
    // each with its folders; both fold with a click.
    use crate::ui::sidebar::{DONE_KEY, TODO_KEY};
    let collapsed = |key: &str| tui.app.collapsed_dirs.contains(key);
    let chevron = |folded: bool| if folded { "▸" } else { "▾" };
    let mut rows: Vec<(Line, ListRow)> = Vec::new();
    let (done, todo): (Vec<&FileEntry>, Vec<&FileEntry>) = files.iter().partition(|f| tui.app.reviews.is_reviewed(f));
    for (reviewed, list, key) in [(false, &todo, TODO_KEY), (true, &done, DONE_KEY)] {
        if reviewed && list.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push((Line::default(), ListRow::None));
        }
        let title = if reviewed { "REVIEWED" } else { "TO REVIEW" };
        let count_color = if reviewed { p.add } else { p.faint };
        rows.push((
            Line::from(vec![
                Span::styled(format!(" {} {title} ", chevron(collapsed(key))), fg(p.muted).add_modifier(Modifier::BOLD)),
                Span::styled(list.len().to_string(), fg(count_color)),
            ]),
            ListRow::Fold(key.to_owned()),
        ));
        if collapsed(key) {
            continue;
        }
        if list.is_empty() {
            rows.push((Line::from(vec![Span::styled("   ✓ ", fg(p.add)), Span::styled("All files reviewed", fg(p.muted))]), ListRow::None));
        }
        let mut current_dir = None;
        for file in list.iter() {
            let dir = file.dir();
            let dir_key = format!("{key}:{dir}");
            if !dir.is_empty() && current_dir != Some(dir) {
                let shown = tail(dir.trim_end_matches('/'), width.saturating_sub(6));
                rows.push((Line::styled(format!("   {} {shown}", chevron(collapsed(&dir_key))), fg(p.muted)), ListRow::Fold(dir_key.clone())));
            }
            current_dir = Some(dir);
            if !dir.is_empty() && collapsed(&dir_key) {
                continue;
            }
            let indent = if dir.is_empty() { 0 } else { 2 };
            rows.push((file_row(tui, file, width, indent), ListRow::File(file.path.clone())));
        }
    }

    // Keep the selected file in sight, with the row above it when there is room.
    let height = list.height as usize;
    let selected = rows.iter().position(|(_, r)| matches!(r, ListRow::File(p) if Some(p) == tui.app.selected.as_ref()));
    if let Some(i) = selected {
        if i < tui.list_offset + 1 {
            tui.list_offset = i.saturating_sub(1);
        } else if i >= tui.list_offset + height {
            tui.list_offset = i + 1 - height;
        }
    }
    tui.list_offset = tui.list_offset.min(rows.len().saturating_sub(height));
    let shown: Vec<(Line, ListRow)> = rows.into_iter().skip(tui.list_offset).take(height).collect();
    tui.list_rows = shown.iter().map(|(_, r)| r.clone()).collect();
    tui.list_area = list;
    f.render_widget(Paragraph::new(shown.into_iter().map(|(l, _)| l).collect::<Vec<_>>()), list);
}

/// The file filter (`/`): what was typed, with a cursor while typing.
fn filter_line(tui: &Tui, width: usize) -> Line<'static> {
    let p = pal();
    let filter = &tui.app.filter;
    if !tui.filtering && filter.is_empty() {
        return Line::styled(" / filter", fg(p.faint));
    }
    let shown = tail(filter, width.saturating_sub(5));
    let mut spans = vec![Span::styled(" / ", fg(p.accent)), Span::styled(shown, fg(p.text))];
    if tui.filtering {
        spans.push(Span::styled("▏", fg(p.accent)));
    }
    Line::from(spans).style(Style::new().bg(c(if tui.filtering { p.selected } else { p.bg })))
}

/// Before and after, side by side at the same scale, in half blocks: two pixels per character.
fn pictures(f: &mut Frame, area: Rect, images: &Images) {
    let p = pal();
    let sides: Vec<_> = [("Before", &images.old, p.del), ("After", &images.new, p.add)]
        .into_iter()
        .filter_map(|(name, side, color)| Some((name, side.as_ref()?, color)))
        .collect();
    let columns = Layout::horizontal(vec![Constraint::Fill(1); sides.len()]).spacing(1).split(area);
    let Some(room) = columns.first().map(|r| (r.width.saturating_sub(2), r.height.saturating_sub(2))) else { return };
    if room.0 == 0 || room.1 == 0 {
        return;
    }
    let (w, h) = images.shown().fold((1, 1), |(w, h), i| (i.width.max(w), i.height.max(h)));
    let scale = (f32::from(room.0) / w as f32).min(f32::from(room.1) * 2.0 / h as f32).min(1.0);
    for ((name, side, color), column) in sides.into_iter().zip(columns.iter()) {
        let detail = match side {
            Ok(picture) => picture.describe(),
            Err(e) => format!("cannot be shown: {e}"),
        };
        let caption = [Span::styled(format!(" {name} "), fg(color).add_modifier(Modifier::BOLD)), Span::styled(detail, fg(p.muted))];
        f.render_widget(Paragraph::new(Line::from(caption.to_vec())), Rect { height: 1, ..*column });
        let Ok(picture) = side else { continue };
        let cells = |size: u32| ((size as f32 * scale).round() as usize).max(1);
        let (w, h) = (cells(picture.width), cells(picture.height));
        let lines: Vec<Line> = (0..h)
            .step_by(2)
            .map(|y| {
                let cell = |x| {
                    let top = fg(picture.sample((x, w), (y, h)));
                    // An odd last row is half a character high.
                    let style = if y + 1 < h { top.bg(c(picture.sample((x, w), (y + 1, h)))) } else { top };
                    Span::styled("▀", style)
                };
                (0..w).map(cell).collect::<Vec<_>>().into()
            })
            .collect();
        f.render_widget(Paragraph::new(lines), Rect { x: column.x + 1, y: column.y + 2, width: room.0, height: room.1 });
    }
}

fn diff_pane(tui: &mut Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let [head, body] = Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
    tui.diff_area = body;
    let app = &mut tui.app;
    let message = |text: &str| Paragraph::new(Line::styled(text.to_owned(), fg(p.muted))).alignment(Alignment::Center);
    let centered = Rect { y: body.y + body.height / 3, height: 1, ..body };

    let Some(file) = app.selected_file().cloned() else {
        if app.snapshot.as_ref().is_some_and(|s| s.files.is_empty()) {
            f.render_widget(message("Nothing to review: the working tree is clean"), centered);
        }
        return;
    };

    f.render_widget(Block::new().style(Style::new().bg(c(p.panel))), head);
    let (letter_fg, _) = theme::status_colors(file.kind(app.scope));
    let (added, deleted) = stats_text(&file, app.scope);
    let mut title = vec![
        Span::raw(" "),
        Span::styled(file.kind(app.scope).letter(), fg(letter_fg).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
    ];
    if let Some(orig) = &file.orig_path {
        title.push(Span::styled(format!("{orig} → "), fg(p.muted)));
    }
    title.extend([
        Span::styled(file.path.clone(), Style::new().add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(added, fg(p.add)),
        Span::raw(" "),
        Span::styled(deleted, fg(p.del)),
    ]);
    f.render_widget(Paragraph::new(Line::from(title)), head);
    let mut right = Vec::new();
    if app.reviews.is_reviewed(&file) {
        right.push(Span::styled("✓ Reviewed  ", fg(p.add).add_modifier(Modifier::BOLD)));
    }
    let view = match app.view {
        _ if app.loaded.as_ref().is_some_and(|l| l.images.is_some()) => "",
        ViewMode::Split => "Side by side ",
        ViewMode::Unified => "Unified ",
    };
    right.push(Span::styled(view, fg(p.muted)));
    f.render_widget(Paragraph::new(Line::from(right)).alignment(Alignment::Right), head);

    let Some(loaded) = app.loaded.clone() else {
        if app.selected_at.elapsed() >= LOADING_AFTER {
            f.render_widget(message("Loading…"), centered);
        }
        return;
    };
    let d = &loaded.diff;
    if let Some(images) = &loaded.images {
        return pictures(f, body, images);
    }
    if d.binary {
        f.render_widget(message("Binary file: no diff to show"), centered);
        return;
    }
    if d.hunks.is_empty() {
        f.render_widget(message("No changes to the content"), centered);
        return;
    }

    let layout = app.layout.clone();
    let height = body.height as usize;
    let max = layout.rows.len().saturating_sub(height);
    let mut offset = (app.pending_scroll.take().unwrap_or(app.scroll.offset).max(0.0) as usize).min(max);

    // The line cursor: at the top of a diff just opened; the view follows it when it moves,
    // and it stays in sight when the view moves.
    if tui.cursor_for.as_ref() != Some(&loaded.key) {
        tui.cursor_for = Some(loaded.key.clone());
        tui.cursor = offset;
        tui.anchor = None;
    }
    // Not on the blank rows around the diff.
    let (first, last) = super::cursor_range(&layout.rows);
    tui.cursor = tui.cursor.clamp(first, last);
    if tui.anchor.is_some_and(|a| a > last) {
        tui.anchor = None;
    }
    if std::mem::take(&mut tui.cursor_moved) {
        if tui.cursor < offset {
            offset = tui.cursor.saturating_sub(first);
        } else if tui.cursor >= offset + height {
            offset = (tui.cursor + 2).saturating_sub(height).min(max);
        }
    } else {
        let (top, bottom) = (offset.max(first), (offset + height).saturating_sub(1).min(last));
        if top <= bottom {
            tui.cursor = tui.cursor.clamp(top, bottom);
        }
    }

    let max_no = d.hunks.iter().flat_map(|h| &h.lines).flat_map(|l| [l.old_no, l.new_no]).flatten().max().unwrap_or(0);
    let digits = (max_no.max(d.source.len() as u32)).to_string().len().max(3);
    let split = app.view == ViewMode::Split;
    // Side by side: the cursor's column, then two halves around a separator.
    let half = split.then(|| (body.width as usize).saturating_sub(2) / 2);
    let code_w = match half {
        Some(half) => half.saturating_sub(digits + 4),
        None => (body.width as usize).saturating_sub(1 + 2 * digits + 5),
    };
    let max_x = (d.max_chars + 1).saturating_sub(code_w) as f32;
    let offset_x = app.pending_hscroll.take().unwrap_or(app.scroll.offset_x).clamp(0.0, max_x);
    app.scroll.offset = offset as f32;
    app.scroll.viewport_h = height as f32;
    app.scroll.content_h = layout.rows.len() as f32;
    app.scroll.offset_x = offset_x;
    app.scroll.max_x = max_x;

    let picked = tui.anchor.map(|a| a.min(tui.cursor)..=a.max(tui.cursor));
    let rows = Rows {
        diff: d,
        hidden: &layout.hidden,
        digits,
        skip: offset_x as usize,
        drafts: (app.handoff.drafts.iter().filter(|c| c.path == loaded.key.path)).filter_map(|c| c.lines.clone()).collect(),
        half,
        width: body.width as usize,
    };
    let lines: Vec<Line> = (layout.rows.iter().enumerate().skip(offset).take(height))
        .map(|(i, r)| {
            let mark = if i == tui.cursor {
                Mark::Cursor
            } else if picked.as_ref().is_some_and(|p| p.contains(&i)) {
                Mark::Picked
            } else {
                Mark::None
            };
            rows.line(*r, mark)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), body);
}

/// What the first column of a diff row shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    None,
    Cursor,
    /// One of the lines picked for a comment.
    Picked,
}

/// Turns diff rows into terminal lines.
struct Rows<'a> {
    /// Cells across the pane: each row's colors reach its end.
    width: usize,
    diff: &'a diff::FileDiff,
    hidden: &'a [u32],
    /// Width of each line number column.
    digits: usize,
    /// Characters of code scrolled out on the left.
    skip: usize,
    /// The lines of the drafts on this file.
    drafts: Vec<Lines>,
    /// Side by side: the width of each half; `None` in the unified view.
    half: Option<usize>,
}

impl Rows<'_> {
    fn line(&self, row: Row, mark: Mark) -> Line<'static> {
        let mut line = self.row(row);
        let p = pal();
        let first = match mark {
            Mark::Cursor => Span::styled("▌", fg(p.accent)),
            Mark::Picked => Span::styled("┃", fg(p.accent)),
            Mark::None => Span::raw(" "),
        };
        line.spans.insert(0, first);
        // A line's style only colors its spans: pad it, so the color reaches the pane's edge.
        let left = self.width.saturating_sub(line.width());
        if left > 0 {
            line.spans.push(Span::raw(" ".repeat(left)));
        }
        // The numbers of picked lines are tinted, like a drag over them in the window.
        if mark == Mark::Picked
            && let Some(numbers) = line.spans.get_mut(1)
        {
            numbers.style = numbers.style.bg(c(p.accent.gamma_multiply(0.35)));
        }
        line
    }

    fn row(&self, row: Row) -> Line<'static> {
        let p = pal();
        let d = self.digits;
        let gutter = " ".repeat(if self.half.is_some() { d + 4 } else { 2 * d + 5 });
        let no = |n: Option<u32>| n.map(|n| n.to_string()).unwrap_or_default();
        match row {
            Row::Gap => Line::from(Span::raw(gutter)),
            Row::Hunk(h) => {
                let hunk = &self.diff.hunks[h];
                let hidden = self.hidden.get(h).copied().unwrap_or(0);
                let fold = if hidden > 0 { format!("  ⋯ {hidden} lines") } else { String::new() };
                Line::from(vec![
                    Span::raw(gutter),
                    Span::raw(format!("@@ -{} +{} @@ {}", hunk.old_start, hunk.new_start, hunk.context)),
                    Span::styled(fold, fg(p.faint)),
                ])
                .style(Style::new().fg(c(p.hunk_text)).bg(c(p.hunk_bg)))
            }
            Row::Fold(g) => {
                let hidden = self.hidden.get(g).copied().unwrap_or(0);
                Line::from(vec![Span::raw(gutter), Span::raw(format!("⋯ {hidden} more lines"))])
                    .style(Style::new().fg(c(p.faint)).bg(c(p.hunk_bg)))
            }
            Row::Line(h, l) => {
                let line = self.diff.line((h, l));
                Line::from(self.code(line, format!("{:>d$} {:>d$} ", no(line.old_no), no(line.new_no)), None))
                    .style(Style::new().bg(c(line_bg(line.kind))))
            }
            Row::Source { old, new } => {
                let Some(line) = self.diff.source.get(new as usize - 1) else { return Line::default() };
                match self.half {
                    Some(half) => self.halves(
                        Some((line, format!("{old:>d$} "))),
                        Some((line, format!("{new:>d$} "))),
                        half,
                    ),
                    None => Line::from(self.code(line, format!("{old:>d$} {new:>d$} "), None)),
                }
            }
            Row::Pair(old, new) => {
                let side = |at: Option<(usize, usize)>, left: bool| {
                    at.map(|at| {
                        let line = self.diff.line(at);
                        (line, format!("{:>d$} ", no(if left { line.old_no } else { line.new_no })))
                    })
                };
                self.halves(side(old, true), side(new, false), self.half.unwrap_or(40))
            }
        }
    }

    /// A side-by-side row: each half cut and padded to `half` cells.
    fn halves(&self, left: Option<(&diff::Line, String)>, right: Option<(&diff::Line, String)>, half: usize) -> Line<'static> {
        let p = pal();
        let mut spans = Vec::new();
        for (i, side) in [left, right].into_iter().enumerate() {
            if i == 1 {
                spans.push(Span::styled("│", fg(p.border)));
            }
            match side {
                Some((line, numbers)) => spans.extend(self.code(line, numbers, Some(half))),
                None => spans.push(Span::styled(" ".repeat(half), Style::new().bg(c(p.tint(6))))),
            }
        }
        Line::from(spans)
    }

    /// The gutter (`numbers`, then the sign) and the code of one line, each span with the
    /// line's background. With a `width`, cut and padded to exactly that many cells.
    fn code(&self, line: &diff::Line, numbers: String, width: Option<usize>) -> Vec<Span<'static>> {
        let p = pal();
        let bg = line_bg(line.kind);
        let (gutter_bg, num, sign, sign_color) = match line.kind {
            LineKind::Context => (p.bg, p.faint, ' ', p.faint),
            LineKind::Add => (p.add_gutter, p.add_num, '+', p.add),
            LineKind::Del => (p.del_gutter, p.del_num, '-', p.del),
        };
        // Comments: on the side the agent sees (deleted lines on the old one), with a mark
        // where each one ends.
        let old = line.kind == LineKind::Del;
        let side_no = if old { line.old_no } else { line.new_no };
        let on = |l: &&Lines| side_no.is_some_and(|n| l.covers(old, n, &line.text));
        let commented = self.drafts.iter().any(|l| on(&l));
        let ends = self.drafts.iter().any(|l| on(&l) && Some(l.end) == side_no);
        let num_style = if commented { fg(p.accent).add_modifier(Modifier::BOLD) } else { fg(num) };
        let sign = if ends { Span::styled(" ◆ ", fg(p.accent)) } else { Span::styled(format!(" {sign} "), fg(sign_color)) };
        let mut used = numbers.width() + 3;
        let mut spans = vec![Span::styled(numbers, num_style.bg(c(gutter_bg))), sign.patch_style(Style::new().bg(c(bg)))];

        // The highlighted text, or the plain one if it has not been highlighted.
        let job = &line.job;
        let pieces: Vec<(&str, Color32, Color32)> = if job.sections.is_empty() {
            vec![(line.text.as_str(), p.text, Color32::TRANSPARENT)]
        } else {
            job.sections
                .iter()
                .map(|s| (&job.text[s.byte_range.start.0..s.byte_range.end.0], s.format.color, s.format.background))
                .collect()
        };
        let room = width.map_or(usize::MAX, |w| w.saturating_sub(used));
        let mut skip = self.skip;
        let (mut taken, mut full) = (0, false);
        for (text, color, background) in pieces {
            let mut shown = String::new();
            for ch in text.chars() {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let w = ch.width().unwrap_or(0);
                if taken + w > room {
                    full = true;
                    break;
                }
                taken += w;
                shown.push(ch);
            }
            if !shown.is_empty() {
                let background = if background == Color32::TRANSPARENT { bg } else { background };
                spans.push(Span::styled(shown, fg(color).bg(c(background))));
            }
            if full {
                break;
            }
        }
        if let Some(width) = width {
            used += taken;
            spans.push(Span::styled(" ".repeat(width.saturating_sub(used)), Style::new().bg(c(bg))));
        }
        spans
    }
}

fn line_bg(kind: LineKind) -> Color32 {
    let p = pal();
    match kind {
        LineKind::Context => p.bg,
        LineKind::Add => p.add_bg,
        LineKind::Del => p.del_bg,
    }
}

fn status_bar(tui: &Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let app = &tui.app;
    f.render_widget(Block::new().style(Style::new().bg(c(p.panel))), area);
    let left = match &app.error {
        Some(e) => Line::styled(format!(" {e}"), fg(p.del)),
        None => {
            let key = |k: &str, what: &str| {
                [Span::styled(format!(" {k}"), fg(p.text)), Span::styled(format!(" {what} "), fg(p.muted))]
            };
            // Lines still hidden in the fold whose header the cursor is on.
            let hidden = match tui.app.layout.rows.get(tui.cursor) {
                Some(Row::Hunk(g) | Row::Fold(g)) => tui.app.layout.hidden.get(*g).copied().unwrap_or(0),
                _ => 0,
            };
            let more = format!("show {} more lines", hidden.min(diff::EXPAND_STEP));
            let keys = if tui.app.comment.is_some() {
                vec![key("Esc", "done"), key("Enter", "new line")]
            } else if tui.help.is_some() {
                vec![key("j/k", "scroll"), key("Esc", "close")]
            } else if tui.themes.is_some() {
                vec![key("j/k", "try"), key("Enter", "keep"), key("Esc", "go back")]
            } else if tui.filtering {
                vec![key("↑/↓", "file"), key("Enter", "done"), key("Ctrl+U", "clear")]
            } else if hidden > 0 {
                vec![key("e", &more), key("E", "show all"), key("j/k", "line")]
            } else if tui.list.is_some() {
                vec![key("j/k", "move"), key("Enter", "edit"), key("Esc", "close")]
            } else if tui.anchor.is_some() {
                vec![key("j/k", "more lines"), key("c", "comment on them"), key("Esc", "cancel")]
            } else {
                vec![
                    key("n/p", "file"),
                    key("j/k", "line"),
                    key("Space", "reviewed"),
                    key("v", "view"),
                    key("/", "filter"),
                    key("V", "pick lines"),
                    key("c", "comment"),
                    key("t", "theme"),
                    key("?", "help"),
                    key("Esc", "close"),
                ]
            };
            Line::from(keys.concat())
        }
    };
    let mut right = Vec::new();
    if let Some(loaded) = &app.loaded {
        right.push(Span::styled(format!("{}  ", loaded.language), fg(p.muted)));
    }
    let secs = app.last_refresh.elapsed().as_secs();
    right.push(Span::styled(format!("updated {secs} s ago "), fg(p.faint)));
    left_and_right(f, area, left, Line::from(right));
}

/// A rectangle `w` × `h` in the middle of `area`.
fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 3, width: w, height: h }
}

fn panel(f: &mut Frame, rect: Rect, title: &str) -> Rect {
    let p = pal();
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(p.accent))
        .title(Span::styled(format!(" {title} "), fg(p.text).add_modifier(Modifier::BOLD)))
        .style(Style::new().bg(c(p.panel)).fg(c(p.text)));
    f.render_widget(Clear, rect);
    let inner = block.inner(rect);
    f.render_widget(block, rect);
    Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner }
}

/// The panel to write a comment: where it goes, the code it is on and the text.
fn comment_panel(tui: &mut Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let Some(editor) = &tui.app.comment else { return };
    let comment = &editor.comment;
    let general = comment.path.is_empty();
    let quote: Vec<&str> = comment.lines.as_ref().map(|l| l.code.split('\n').collect()).unwrap_or_default();
    let more = quote.len().saturating_sub(MAX_QUOTE);
    let quote_h = quote.len().min(MAX_QUOTE) + usize::from(more > 0);
    let place_h = usize::from(!general);
    let height = 2 + place_h + quote_h + usize::from(quote_h > 0) + TEXT_ROWS + 2;
    let rect = centered(area, 84.min(area.width.saturating_sub(4)), height as u16);
    let title = if general { "Comment on the whole change" } else { "Request changes" };
    let inner = panel(f, rect, title);
    let width = inner.width as usize;
    tui.text_width = width.saturating_sub(2).max(2);

    let mut y = inner.y;
    let mut put = |f: &mut Frame, line: Line, h: u16| {
        f.render_widget(Paragraph::new(line), Rect { y, height: h, ..inner });
        y += h;
    };
    if !general {
        put(f, Line::styled(tail(&comment.place(), width), fg(p.muted)), 1);
    }
    for l in quote.iter().take(MAX_QUOTE) {
        put(f, Line::styled(format!(" {l}"), fg(p.text)).style(Style::new().bg(c(p.bg))), 1);
    }
    if more > 0 {
        put(f, Line::styled(format!(" … {more} more"), fg(p.muted)).style(Style::new().bg(c(p.bg))), 1);
    }
    if quote_h > 0 {
        y += 1;
    }

    // The text, scrolled to keep the cursor in sight.
    let box_rect = Rect { y, height: TEXT_ROWS as u16, ..inner };
    f.render_widget(Block::new().style(Style::new().bg(c(p.bg))), box_rect);
    let text = tui.text.get_or_insert_with(|| super::editor::TextBox::new(&comment.text));
    let (rows, (row, col)) = text.layout(tui.text_width);
    let first = (row + 1).saturating_sub(TEXT_ROWS);
    let shown: Vec<Line> = if text.is_empty() {
        let hint = if general { "What should the agent change?" } else { "What should the agent change here?" };
        vec![Line::styled(format!(" {hint}"), fg(p.faint))]
    } else {
        rows.iter().skip(first).take(TEXT_ROWS).map(|r| Line::raw(format!(" {r}"))).collect()
    };
    f.render_widget(Paragraph::new(shown), box_rect);
    f.set_cursor_position((box_rect.x + 1 + col as u16, box_rect.y + (row - first) as u16));
    y += TEXT_ROWS as u16 + 1;

    let deletes = if tui.app.handoff.draft(comment).is_some() { " · empty text deletes it" } else { "" };
    let hint = format!("Esc done{deletes} · the agent {}", crate::ui::handoff::GETS_THEM);
    f.render_widget(Paragraph::new(Line::styled(tail_end(&hint, width), fg(p.muted))), Rect { y, height: 1, ..inner });
}

/// `text` cut to `width` characters by dropping its end.
fn tail_end(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// The comments so far, to open one: also the only way to those whose lines are gone.
fn drafts_panel(tui: &Tui, f: &mut Frame, area: Rect, selected: usize) {
    let p = pal();
    let drafts = &tui.app.handoff.drafts;
    let rows = (area.height as usize).saturating_sub(6).max(2) / 2;
    let rect = centered(area, 72.min(area.width.saturating_sub(4)), (drafts.len().min(rows) * 2 + 2) as u16);
    let inner = panel(f, rect, "Comments for the agent");
    let width = inner.width as usize;
    let first = (selected + 1).saturating_sub(rows);
    let mut lines = Vec::new();
    for (i, d) in drafts.iter().enumerate().skip(first).take(rows) {
        let style = if i == selected { Style::new().bg(c(p.selected)) } else { Style::new() };
        let text = d.text.lines().next().unwrap_or_default();
        lines.push(Line::styled(tail(&d.place(), width), fg(p.muted)).style(style));
        lines.push(Line::styled(tail_end(text, width), fg(p.text)).style(style));
    }
    f.render_widget(Paragraph::new(lines), inner);
}

/// Every key, by what it is for.
const HELP: &[(&str, &[(&str, &str)])] = &[
    ("Files", &[
        ("n / p", "next / previous file (pending ones first)"),
        ("Space", "mark as reviewed, and go to the next one to review"),
        ("A", "mark every file in the list as reviewed"),
        ("1 2 3, Tab", "All, Staged or Unstaged changes"),
        ("/", "filter files (Esc afterwards clears it)"),
        ("s", "sidebar: just the progress and a mark per file, or all"),
        ("click", "a file to show it, a section or folder to fold it"),
    ]),
    ("Diff", &[
        ("j / k, ↓ ↑", "line cursor (g / G first / last)"),
        ("PgDn PgUp", "a page down / up (Ctrl+F Ctrl+B too, Ctrl+D Ctrl+U half)"),
        ("h / l, ← →", "scroll sideways"),
        ("v", "unified or side by side"),
        ("K / J", "20 more unchanged lines above / below the hunk"),
        ("e / E", "on a hunk header: 20 more unchanged lines / all"),
    ]),
    ("Comments for the agent", &[
        ("V", "pick lines from the cursor (drag with the mouse too)"),
        ("c", "comment on the picked lines, or on the file"),
        ("C", "comment on the whole change"),
        ("L", "list the comments, to open one again"),
        ("Esc", "close a comment: it is kept (an empty one is removed)"),
        ("F", "close and notify the agent: it gets the comments, or your approval"),
    ]),
    ("Other", &[
        ("t", "theme"),
        ("drag │", "resize the file list (the line beside it)"),
        ("U", "update AfterSight, when a new version is out"),
        ("Ctrl+R", "read the repository again"),
        ("?", "this help"),
        ("Esc", "close: with comments, the agent gets them (like F)"),
        ("q, Ctrl+C", "quit"),
    ]),
];

fn help_panel(tui: &mut Tui, f: &mut Frame, area: Rect) {
    let p = pal();
    let key_w = HELP.iter().flat_map(|(_, keys)| keys.iter()).map(|(k, _)| k.width()).max().unwrap_or(0) + 2;
    let mut lines = Vec::new();
    for (i, (title, keys)) in HELP.iter().enumerate() {
        if i > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::styled(title.to_uppercase(), fg(p.muted).add_modifier(Modifier::BOLD)));
        for (k, what) in keys.iter() {
            lines.push(Line::from(vec![
                Span::styled(format!("{k:<key_w$}"), fg(p.accent)),
                Span::styled(what.to_string(), fg(p.text)),
            ]));
        }
    }
    let height = (lines.len() as u16 + 2).min(area.height.saturating_sub(2));
    let rect = centered(area, 76.min(area.width.saturating_sub(4)), height);
    let scrolls = lines.len() + 2 > height as usize;
    let inner = panel(f, rect, if scrolls { "Keys · j/k for more" } else { "Keys" });
    let max = lines.len().saturating_sub(inner.height as usize);
    let offset = tui.help.unwrap_or(0).min(max);
    tui.help = Some(offset);
    f.render_widget(Paragraph::new(lines.into_iter().skip(offset).collect::<Vec<_>>()), inner);
}

/// The themes, each with a sample of its colors; the selected one is the one on screen.
fn themes_panel(f: &mut Frame, area: Rect, selected: usize) {
    let p = pal();
    let rows = (area.height as usize).saturating_sub(6).max(3);
    let height = theme::PALETTES.len().min(rows) as u16 + 2;
    let rect = centered(area, 52.min(area.width.saturating_sub(4)), height);
    let inner = panel(f, rect, "Theme");
    let first = (selected + 1).saturating_sub(rows);
    let name_w = theme::PALETTES.iter().map(|t| t.name.width()).max().unwrap_or(0);
    let lines: Vec<Line> = (theme::PALETTES.iter().enumerate().skip(first).take(rows))
        .map(|(i, t)| {
            let on = i == selected;
            let mut spans = vec![
                Span::styled(if on { "● " } else { "  " }, fg(p.accent)),
                Span::styled(format!("{:<name_w$}  ", t.name), fg(p.text)),
            ];
            // The theme's own colors, on its own background.
            for color in [t.text, t.accent, t.add, t.del, t.syntax.keyword, t.syntax.string] {
                let [r, g, b, _] = color.to_srgba_unmultiplied();
                let [br, bg, bb, _] = t.bg.to_srgba_unmultiplied();
                spans.push(Span::styled("■", Style::new().fg(Color::Rgb(r, g, b)).bg(Color::Rgb(br, bg, bb))));
            }
            spans.push(Span::styled(if t.dark { "  dark" } else { "  light" }, fg(p.faint)));
            let used: usize = spans.iter().map(|s| s.width()).sum();
            spans.push(Span::raw(" ".repeat((inner.width as usize).saturating_sub(used))));
            let line = Line::from(spans);
            if on { line.style(Style::new().bg(c(p.selected))) } else { line }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}
