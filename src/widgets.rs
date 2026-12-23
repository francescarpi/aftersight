//! Custom widgets in the app's style.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2,
    text::LayoutJob, text::TextFormat, vec2, Galley,
};
use std::sync::Arc;

use crate::git::{Kind, Stats};
use crate::icons::{self, Icon};
use crate::theme::{self, *};

pub const SHORTCUT_MOD: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl+" };

/// Button with optional icon, label and keyboard hint.
pub fn button(ui: &mut Ui, icon: Option<Icon>, label: &str, shortcut: Option<&str>, primary: bool) -> Response {
    let font = theme::ui_font(12.5);
    let text_color = if primary { pal().on_accent } else { pal().text };
    let label_galley = ui.painter().layout_no_wrap(label.to_owned(), font, text_color);
    let kbd_galley = shortcut.map(|s| ui.painter().layout_no_wrap(s.to_owned(), theme::mono(10.0), pal().muted));

    let pad = 12.0;
    let icon_w = if icon.is_some() { 14.0 + 7.0 } else { 0.0 };
    let kbd_w = kbd_galley.as_ref().map_or(0.0, |g| g.size().x + 8.0 + 7.0);
    let size = vec2(pad * 2.0 + icon_w + label_galley.size().x + kbd_w, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());

    if ui.is_rect_visible(rect) {
        let hovered = response.hovered();
        let (fill, stroke) = if primary {
            (if hovered { pal().accent.gamma_multiply(1.12) } else { pal().accent }, pal().accent)
        } else {
            (if hovered { pal().seg_on } else { pal().panel_2 }, pal().border)
        };
        let painter = ui.painter();
        painter.rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
        let mut x = rect.left() + pad;
        if let Some(icon) = icon {
            icons::paint(painter, Rect::from_center_size(pos2(x + 7.0, rect.center().y), vec2(14.0, 14.0)), icon, text_color);
            x += icon_w;
        }
        let y = rect.center().y - label_galley.size().y / 2.0;
        let lw = label_galley.size().x;
        painter.galley(pos2(x, y), label_galley, text_color);
        x += lw + 7.0;
        if let Some(g) = kbd_galley {
            kbd_box(painter, pos2(x, rect.center().y), g);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draw a keyboard-hint box whose left edge is at `left_center`.
fn kbd_box(painter: &egui::Painter, left_center: egui::Pos2, galley: std::sync::Arc<egui::Galley>) -> f32 {
    let size = galley.size() + vec2(8.0, 2.0);
    let rect = Rect::from_min_size(pos2(left_center.x, left_center.y - size.y / 2.0), size);
    painter.rect_stroke(rect, CornerRadius::same(4), Stroke::new(1.0, pal().border), StrokeKind::Inside);
    painter.galley(rect.min + vec2(4.0, 1.0), galley, pal().muted);
    size.x
}

/// Keyboard hint as a standalone widget.
pub fn kbd(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), theme::mono(10.0), pal().muted);
    let size = galley.size() + vec2(8.0, 2.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    kbd_box(ui.painter(), pos2(rect.left(), rect.center().y), galley);
}

/// Square icon-only button.
pub fn icon_button(ui: &mut Ui, icon: Icon, tooltip: &str, enabled: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    let hovered = enabled && response.hovered();
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(7),
        if hovered { pal().seg_on } else { pal().panel },
        Stroke::new(1.0, pal().border),
        StrokeKind::Inside,
    );
    let color = match (enabled, hovered) {
        (false, _) => pal().faint,
        (true, true) => pal().text,
        (true, false) => pal().muted,
    };
    icons::paint(painter, Rect::from_center_size(rect.center(), vec2(14.0, 14.0)), icon, color);
    let response = response.on_hover_text(tooltip);
    if enabled { response.on_hover_cursor(egui::CursorIcon::PointingHand) } else { response }
}

/// Segmented control; returns true if the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) -> bool {
    let font = theme::ui_font(12.5);
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), pal().text))
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 24.0).collect();
    let size = vec2(widths.iter().sum::<f32>() + 4.0, 30.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(8), pal().panel_2, Stroke::new(1.0, pal().border), StrokeKind::Inside);

    let mut changed = false;
    let mut x = rect.left() + 2.0;
    for (i, ((opt, _), galley)) in options.iter().zip(galleys).enumerate() {
        let seg = Rect::from_min_size(pos2(x, rect.top() + 2.0), vec2(widths[i], rect.height() - 4.0));
        let resp = ui.interact(seg, ui.scope_id().with(("seg", i)), Sense::click());
        let on = *value == *opt;
        if on {
            ui.painter().rect_filled(seg, CornerRadius::same(6), pal().seg_on);
        }
        let color = if on || resp.hovered() { pal().text } else { pal().muted };
        ui.painter().galley(seg.center() - galley.size() / 2.0, galley, color);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
            *value = *opt;
            changed = true;
        }
        x += widths[i];
    }
    changed
}

/// Rounded square with the status letter.
pub fn paint_badge(painter: &egui::Painter, rect: Rect, kind: Kind) {
    let (fg, bg) = theme::status_colors(kind);
    painter.rect_filled(rect, CornerRadius::same(5), bg);
    painter.text(rect.center(), Align2::CENTER_CENTER, kind.letter(), theme::mono(10.0), fg);
}

pub fn badge(ui: &mut Ui, kind: Kind) {
    let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    paint_badge(ui.painter(), rect, kind);
}

/// "+12 −3" as a layout job (empty parts omitted). `None` means binary.
/// Lays out a path (`dirs` then `name`, joined with `sep`) in at most `max_w`. Leading
/// folders are replaced by "…" until it fits, so the name and its nearest folders stay
/// visible; if even "… name" is too wide, only the name is shown, cut with "…". Returns the
/// galley and whether anything was left out (the caller shows the full path on hover).
pub fn path_galley(
    ui: &Ui,
    dirs: &[&str],
    name: &str,
    sep: &str,
    dir_fmt: &TextFormat,
    name_fmt: &TextFormat,
    max_w: f32,
) -> (Arc<Galley>, bool) {
    let job_for = |kept: usize| {
        let mut job = LayoutJob::default();
        if kept < dirs.len() {
            job.append(&format!("…{sep}"), 0.0, dir_fmt.clone());
        }
        for dir in &dirs[dirs.len() - kept..] {
            job.append(&format!("{dir}{sep}"), 0.0, dir_fmt.clone());
        }
        job.append(name, 0.0, name_fmt.clone());
        job
    };
    for kept in (0..=dirs.len()).rev() {
        let galley = ui.painter().layout_job(job_for(kept));
        if galley.size().x <= max_w {
            return (galley, kept < dirs.len());
        }
    }
    // Not even "… name" fits: show only the name, cut.
    let mut job = LayoutJob::default();
    job.append(name, 0.0, name_fmt.clone());
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(0.0));
    (ui.painter().layout_job(job), true)
}

pub fn stats_job(stats: Option<Stats>, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let fmt = |color: Color32| TextFormat { font_id: theme::mono(size), color, ..Default::default() };
    match stats {
        None => job.append("bin", 0.0, fmt(pal().muted)),
        Some(s) => {
            if s.added > 0 || s.deleted == 0 {
                job.append(&format!("+{}", s.added), 0.0, fmt(pal().add));
            }
            if s.deleted > 0 {
                job.append(&format!("−{}", s.deleted), if s.added > 0 { 6.0 } else { 0.0 }, fmt(pal().del));
            }
        }
    }
    job
}

/// Five little cells showing the added/deleted proportion.
pub fn paint_stat_bar(painter: &egui::Painter, left_center: egui::Pos2, stats: Option<Stats>) -> f32 {
    const N: usize = 5;
    let (w, h, gap) = (5.0, 8.0, 1.5);
    let (na, nd) = match stats {
        Some(s) if s.added + s.deleted > 0 => {
            let total = (s.added + s.deleted) as f32;
            let na = ((s.added as f32 / total) * N as f32).round() as usize;
            let nd = if s.deleted > 0 { ((s.deleted as f32 / total) * N as f32).round().max(1.0) as usize } else { 0 };
            (na.min(N), nd.min(N - na.min(N)))
        }
        _ => (0, 0),
    };
    for i in 0..N {
        let color = if i < na {
            pal().add
        } else if i < na + nd {
            pal().del
        } else {
            pal().stat_empty
        };
        let min = pos2(left_center.x + i as f32 * (w + gap), left_center.y - h / 2.0);
        painter.rect_filled(Rect::from_min_size(min, vec2(w, h)), CornerRadius::same(1), color);
    }
    N as f32 * (w + gap) - gap
}

/// "Reviewed" toggle for the file header: outlined when pending, green when reviewed.
pub fn review_toggle(ui: &mut Ui, reviewed: bool) -> Response {
    let font = theme::ui_font(12.5);
    let color = if reviewed { pal().add } else { pal().text };
    let label = ui.painter().layout_no_wrap("Reviewed".to_owned(), font, color);
    let key = ui.painter().layout_no_wrap("Space".to_owned(), theme::mono(10.0), pal().muted);
    let size = vec2(12.0 + 15.0 + 8.0 + label.size().x + 8.0 + key.size().x + 8.0 + 10.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let (fill, stroke) = if reviewed {
        (pal().add.gamma_multiply(if hovered { 0.18 } else { 0.12 }), pal().add.gamma_multiply(0.5))
    } else {
        (if hovered { pal().seg_on } else { pal().panel_2 }, pal().border)
    };
    let painter = ui.painter();
    painter.rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, stroke), StrokeKind::Inside);

    let c = pos2(rect.left() + 12.0 + 7.5, rect.center().y);
    if reviewed {
        painter.circle_filled(c, 7.5, pal().add);
        icons::paint(painter, Rect::from_center_size(c, vec2(11.0, 11.0)), Icon::Check, pal().bg);
    } else {
        painter.circle_stroke(c, 7.0, Stroke::new(1.3, if hovered { pal().text } else { pal().muted }));
    }
    let x = c.x + 7.5 + 8.0;
    let lw = label.size().x;
    painter.galley(pos2(x, rect.center().y - label.size().y / 2.0), label, color);
    kbd_box(painter, pos2(x + lw + 8.0, rect.center().y), key);

    let tip = if reviewed { "Mark as not reviewed (Space)" } else { "Mark as reviewed and go to the next file (Space)" };
    response.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}
