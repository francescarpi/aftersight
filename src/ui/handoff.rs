//! What ties the window to a waiting agent: the bar that says so and lists the
//! comments for it, and the panel to write one.

use eframe::egui::{self, Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Modifiers, RichText, Sense, Stroke, Ui, vec2};

use crate::app::App;
use crate::handoff::Comment;
use crate::icons::Icon;
use crate::theme::{self, pal};
use crate::widgets::{self, SHORTCUT_MOD};

const WIDTH: f32 = 560.0;
/// Lines of code shown in the panel above a comment on them.
const MAX_QUOTE: usize = 8;

/// The comment being written.
pub struct CommentEditor {
    pub comment: Comment,
    /// Frames shown. The text box takes the keyboard on the second one, so the `c` that
    /// opened the panel is not typed into it.
    frames: u32,
}

impl CommentEditor {
    pub fn new(comment: Comment) -> Self {
        CommentEditor { comment, frames: 0 }
    }
}

/// When the agent gets the comments.
pub const GETS_THEM: &str = "gets your comments when you close and notify it";
/// What ending the review needs.
const CANNOT_END: &str = "Review every file or leave a comment first";

pub fn comments(n: usize) -> String {
    format!("{n} {}", if n == 1 { "comment" } else { "comments" })
}

/// Title and detail of the bar, if there is anything to say.
pub fn bar_text(app: &App) -> Option<(String, String)> {
    let h = &app.handoff;
    if let Some(summary) = &h.request {
        let title = if h.undelivered > 0 {
            "Giving your comments to the agent…"
        } else if app.all_reviewed() {
            "Every file is reviewed: close to let the agent know"
        } else {
            "An agent is waiting for your review"
        };
        return Some((title.into(), summary.split_whitespace().collect::<Vec<_>>().join(" ")));
    }
    if h.undelivered > 0 {
        return Some((
            format!("{} for the agent", comments(h.undelivered)),
            "No agent is waiting: it gets them when it next asks for a review".into(),
        ));
    }
    (!h.drafts.is_empty()).then(|| ("No agent is waiting".into(), format!("The next one {GETS_THEM}")))
}

pub fn bar(app: &mut App, ui: &mut Ui) {
    let Some((title, detail)) = bar_text(app) else { return };
    egui::Panel::top("handoff")
        .exact_size(44.0)
        .frame(Frame::new().fill(pal().accent.gamma_multiply(0.14)).inner_margin(Margin::symmetric(20, 0)))
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                // Leave room to read who is waiting.
                let narrow = ui.available_width() < 900.0;
                let label = if narrow { "Close and notify" } else { "Close and notify agent" };
                let end = ui
                    .add_enabled_ui(app.can_end_review(), |ui| widgets::button(ui, None, label, None, true))
                    .inner
                    .on_hover_text(format!("End the review: the agent gets your comments, or your approval ({SHORTCUT_MOD}Shift+↵)"))
                    .on_disabled_hover_text(CANNOT_END);
                if end.clicked() {
                    app.end_review();
                }
                if !app.handoff.drafts.is_empty() {
                    let label = comments(app.handoff.drafts.len());
                    let show = widgets::button(ui, None, &label, None, false)
                        .on_hover_text(format!("Show them. The agent {GETS_THEM}"));
                    egui::Popup::menu(&show).width(LIST_WIDTH).show(|ui| drafts(app, ui));
                }
                let tip = "Comment on the whole change (Shift+C)";
                let general = if narrow {
                    widgets::icon_button(ui, Icon::Comment, tip, true)
                } else {
                    widgets::button(ui, Some(Icon::Comment), "General comment", None, false).on_hover_text(tip)
                };
                if general.clicked() {
                    app.edit_comment(Comment::default());
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 4.0, pal().accent);
                    let line = |text: String, color| {
                        egui::Label::new(RichText::new(text).font(theme::ui_font(12.5)).color(color)).truncate()
                    };
                    ui.add(line(title, pal().text));
                    ui.add(line(detail, pal().muted));
                });
            });
        });
}

const LIST_WIDTH: f32 = 420.0;

/// The comments so far: where and what. Also the only way to the ones whose lines
/// are no longer there.
fn drafts(app: &mut App, ui: &mut Ui) {
    ui.set_width(LIST_WIDTH);
    let mut open = None;
    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
        for c in &app.handoff.drafts {
            let (rect, resp) = ui.allocate_exact_size(vec2(LIST_WIDTH, 44.0), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(6), pal().tint(14));
            }
            let first = c.text.lines().next().unwrap_or_default();
            for (text, font, color, y) in [
                (short_place(c).as_str(), theme::mono(11.0), pal().muted, 5.0),
                (first, theme::ui_font(13.0), pal().text, 21.0),
            ] {
                let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 16.0);
                let galley = ui.painter().layout_job(job);
                ui.painter().galley(rect.min + vec2(8.0, y), galley, color);
            }
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.on_hover_text(format!("{}\n\n{}", c.place(), c.text)).clicked() {
                open = Some(c.clone());
            }
        }
    });
    if let Some(c) = open {
        ui.close();
        app.open_draft(c);
    }
}

/// The place of a comment without the folders, so the line numbers are never cut off.
fn short_place(c: &Comment) -> String {
    let name = c.path.rsplit('/').next().unwrap_or_default().to_owned();
    Comment { path: name, ..c.clone() }.place()
}

/// The panel to write a comment. Closing it in any way keeps the text as a draft.
pub fn editor(app: &mut App, ctx: &egui::Context) {
    let Some(mut editor) = app.comment.take() else { return };
    let p = pal();
    let mut close = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    let response = egui::Modal::new(egui::Id::unique("comment"))
        .backdrop_color(Color32::from_black_alpha(if p.dark { 150 } else { 90 }))
        .frame(
            Frame::new()
                .fill(p.panel)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing = vec2(8.0, 12.0);
            let general = editor.comment.path.is_empty();
            let title = if general { "Comment on the whole change" } else { "Request changes" };
            ui.label(RichText::new(title).font(theme::ui_font(15.5)).color(p.text).strong());
            if !general {
                // The file, with its lines after the name.
                let place = editor.comment.place();
                let name_at = editor.comment.path.rfind('/').map_or(0, |i| i + 1);
                let dirs: Vec<&str> = place[..name_at].split('/').filter(|d| !d.is_empty()).collect();
                let fmt = |color| egui::TextFormat { font_id: theme::mono(12.0), color, ..Default::default() };
                let (path, _) =
                    widgets::path_galley(ui, &dirs, &place[name_at..], "/", &fmt(p.muted), &fmt(p.text), ui.available_width());
                let (rect, _) = ui.allocate_exact_size(path.size(), Sense::hover());
                ui.painter().galley(rect.min, path, p.text);
            }
            if let Some(lines) = &editor.comment.lines {
                quote(ui, &lines.code);
            }
            let text = ui.add(
                egui::TextEdit::multiline(&mut editor.comment.text)
                    .hint_text(if general { "What should the agent change?" } else { "What should the agent change here?" })
                    .font(theme::ui_font(13.0))
                    .desired_width(f32::INFINITY)
                    .desired_rows(6)
                    .margin(Margin::same(10)),
            );
            if editor.frames == 1 {
                text.request_focus();
            }
            ui.horizontal(|ui| {
                let hint = format!("The agent {GETS_THEM}");
                ui.label(RichText::new(hint).font(theme::ui_font(11.5)).color(p.muted));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close |= widgets::button(ui, None, "Done", Some(&format!("{SHORTCUT_MOD}↵")), false).clicked();
                    if app.handoff.draft(&editor.comment).is_some()
                        && widgets::icon_button(ui, Icon::Close, "Delete comment", true).clicked()
                    {
                        editor.comment.text.clear();
                        close = true;
                    }
                });
            });
        });
    if close || response.should_close() {
        app.save_comment(editor.comment);
    } else {
        if editor.frames == 0 {
            ctx.request_repaint();
        }
        editor.frames += 1;
        app.comment = Some(editor);
    }
}

/// The code a comment is on.
fn quote(ui: &mut Ui, code: &str) {
    Frame::new().fill(pal().bg).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 3.0;
        let line = |text: &str, color| egui::Label::new(RichText::new(text).font(theme::mono(12.0)).color(color)).truncate();
        for l in code.split('\n').take(MAX_QUOTE) {
            ui.add(line(l, pal().text));
        }
        let more = code.split('\n').count().saturating_sub(MAX_QUOTE);
        if more > 0 {
            ui.add(line(&format!("… {more} more"), pal().muted));
        }
    });
}
