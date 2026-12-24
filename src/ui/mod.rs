//! Drawing: top bar, status bar, and the layout that holds sidebar and diff.

pub mod diff_view;
pub mod handoff;
pub mod image_view;
pub mod settings;
pub mod sidebar;
mod update;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, ViewportCommand,
    vec2,
};

use crate::app::{App, Shared, ImageMode, ViewMode};
use crate::icons::Icon;
use crate::theme::{self, *};
use crate::widgets::{self, SHORTCUT_MOD};

/// On macOS the window content extends under the (transparent) title bar,
/// so the top bar leaves room for the traffic lights and acts as drag area.
pub const CUSTOM_TITLEBAR: bool = cfg!(target_os = "macos");
/// Height of the top bar; the traffic lights are centered in it.
pub const TOP_BAR_H: f32 = 52.0;
/// Distance from the window's left edge to the close button.
#[cfg(target_os = "macos")]
pub const TRAFFIC_LIGHTS_LEFT: f32 = 20.0;

pub fn show(app: &mut App, shared: &mut Shared, ui: &mut Ui) {
    top_bar(app, ui);
    status_bar(app, shared, ui);
    if app.repo.is_some() {
        sidebar::show(app, ui);
    }
    egui::CentralPanel::no_frame()
        .frame(Frame::new().fill(pal().bg))
        .show(ui, |ui| {
            handoff::bar(app, ui);
            diff_view::show(app, ui);
        });
    handoff::editor(app, ui.ctx());
    if app.settings_open {
        settings::show(app, shared, ui.ctx());
    }
}

/// Whether macOS is already dragging the window, because the press was on its own title bar.
fn native_drag(ui: &Ui) -> bool {
    #[cfg(target_os = "macos")]
    if let Some(press) = ui.input(|i| i.pointer.press_origin()) {
        return crate::macos::drags_from(press.y * ui.ctx().zoom_factor());
    }
    let _ = ui;
    false
}

fn top_bar(app: &mut App, ui: &mut Ui) {
    // Leave room for the traffic lights (≈ 52 pt wide) plus the same margin on their right.
    let left = if CUSTOM_TITLEBAR { 92 } else { 16 };
    egui::Panel::top("topbar")
        .exact_size(TOP_BAR_H)
        .frame(Frame::new().fill(pal().panel).inner_margin(Margin { left, right: 16, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            if CUSTOM_TITLEBAR {
                let bg = ui.interact(ui.max_rect(), ui.scope_id().with("drag"), Sense::click_and_drag());
                // Never both: with two drags at once the window can end up somewhere else.
                if bg.drag_started() && !native_drag(ui) {
                    ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if bg.double_clicked() {
                    let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
                    ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
                }
            }

            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                logo(ui, 26.0);

                if let Some(root) = app.repo.clone() {
                    let name = root.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
                    repo_title(ui, &name, &tilde(&root));
                    if let Some(snap) = &app.snapshot {
                        branch_pill(ui, &snap.branch);
                    }
                    let (n, totals) = app.scope_totals();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let word = if n == 1 { "file" } else { "files" };
                        ui.label(RichText::new(format!("{n} {word}")).font(theme::mono(12.0)).color(pal().muted));
                        ui.label(widgets::stats_job(Some(totals), 12.0));
                    });
                } else {
                    ui.label(RichText::new("AfterSight").font(theme::ui_font(14.0)).color(pal().text).strong());
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if widgets::button(ui, Some(Icon::Folder), "Open repo", None, true).clicked() {
                        app.pick_folder();
                    }
                    let tip = format!("Settings ({SHORTCUT_MOD},)");
                    if widgets::icon_button(ui, Icon::Gear, &tip, true).clicked() {
                        app.settings_open = true;
                    }
                    if app.repo.is_some() {
                        let shortcut = format!("{SHORTCUT_MOD}R");
                        if widgets::button(ui, Some(Icon::Refresh), "Refresh", Some(&shortcut), false).clicked() {
                            app.refresh();
                        }
                        // `v` too. Pictures have their own two views.
                        if app.comparing_images() {
                            let modes = [(ImageMode::SideBySide, "Side by side"), (ImageMode::Slider, "Slider")];
                            widgets::segmented(ui, &mut app.image_mode, &modes);
                        } else {
                            let modes = [(ViewMode::Unified, "Unified"), (ViewMode::Split, "Side by side")];
                            widgets::segmented(ui, &mut app.view, &modes);
                        }
                    }
                });
            });
        });
}

fn status_bar(app: &mut App, shared: &mut Shared, ui: &mut Ui) {
    egui::Panel::bottom("statusbar")
        .exact_size(28.0)
        .frame(Frame::new().fill(pal().panel).inner_margin(Margin::symmetric(16, 0)))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 18.0;
                let small = |t: String, c: Color32| RichText::new(t).font(theme::ui_font(11.5)).color(c);
                if let Some(err) = &app.error {
                    status_dot(ui, pal().del);
                    ui.label(small(err.lines().next().unwrap_or_default().to_string(), pal().del)).on_hover_text(err);
                } else if app.repo.is_some() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        status_dot(ui, pal().add);
                        ui.label(small("Watching for changes".into(), pal().muted));
                    });
                    let secs = app.last_refresh.elapsed().as_secs();
                    let ago = if secs == 0 { "just now".to_string() } else { format!("{secs} s ago") };
                    ui.label(small(format!("Updated {ago}"), pal().muted));
                }
                let notice = update::notice(app, &mut shared.updates, ui);

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let hint = "n / p  file · h j k l  scroll · Space  reviewed · c  comment · v  view";
                    if !notice || ui.available_width() > 560.0 {
                        ui.label(small(hint.into(), pal().muted));
                    }
                    if let Some(l) = &app.loaded {
                        ui.label(small(l.language.clone(), pal().muted));
                    }
                });
            });
        });
}

fn status_dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(7.0, 7.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 6.0, color.gamma_multiply(0.18));
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

pub fn logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    let painter = ui.painter();
    // Diagonal accent gradient (top-left violet → bottom-right blue).
    let mut mesh = egui::Mesh::default();
    let r = rect;
    // The logo keeps its own colors on every theme (same as the app icon).
    let (violet, blue) = (theme::rgb(0xa7, 0x8b, 0xfa), theme::rgb(0x60, 0xa5, 0xfa));
    let mid = violet.lerp_to_gamma(blue, 0.5);
    mesh.colored_vertex(r.left_top(), violet);
    mesh.colored_vertex(r.right_top(), mid);
    mesh.colored_vertex(r.right_bottom(), blue);
    mesh.colored_vertex(r.left_bottom(), mid);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
    // Round the corners by painting background-colored corner masks.
    painter.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same((size * 0.27 + 2.0) as u8),
        Stroke::new(4.5, pal().panel),
        egui::StrokeKind::Middle,
    );
    // The eye: an almond made of two quadratic curves, and a round pupil.
    // Coordinates are on a 100×100 grid (same as design/icon.svg).
    let p = |x: f32, y: f32| rect.left_top() + vec2(x, y) * (size / 100.0);
    let quad = |a: egui::Pos2, c: egui::Pos2, b: egui::Pos2| {
        (0..16).map(move |i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            (a.to_vec2() * (u * u) + c.to_vec2() * (2.0 * u * t) + b.to_vec2() * (t * t)).to_pos2()
        })
    };
    let (left, right) = (p(16.0, 50.0), p(84.0, 50.0));
    let outline: Vec<_> = quad(left, p(50.0, 18.0), right).chain(quad(right, p(50.0, 82.0), left)).collect();
    // The eye keeps the logo's own dark ink on every theme.
    let ink = theme::rgb(0x0d, 0x0f, 0x14);
    painter.add(egui::Shape::closed_line(outline, Stroke::new(size * 0.075, ink)));
    painter.circle_filled(rect.center(), size * 0.12, ink);
}

/// Repository name over its path, as one block centered vertically in the bar.
fn repo_title(ui: &mut Ui, name: &str, path: &str) {
    let name = ui.painter().layout_no_wrap(name.to_owned(), theme::ui_font(14.0), pal().text);
    let path = ui.painter().layout_no_wrap(path.to_owned(), theme::mono(11.0), pal().muted);
    let gap = 2.0;
    let size = vec2(name.size().x.max(path.size().x), name.size().y + gap + path.size().y);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let name_h = name.size().y;
    ui.painter().galley(rect.left_top(), name, pal().text);
    ui.painter().galley(rect.left_top() + vec2(0.0, name_h + gap), path, pal().muted);
}

fn branch_pill(ui: &mut Ui, branch: &str) {
    Frame::new()
        .fill(pal().panel_2)
        .stroke(Stroke::new(1.0, pal().border))
        .corner_radius(CornerRadius::same(13))
        .inner_margin(Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                ui.painter().circle_filled(rect.center(), 3.5, pal().accent);
                ui.label(RichText::new(branch).font(theme::mono(12.0)).color(pal().text));
            });
        });
}

/// Path with the home directory shown as `~`.
pub fn tilde(path: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    if let Some(home) = home {
        if let Ok(rest) = path.strip_prefix(&home) {
            return format!("~/{}", rest.display());
        }
    }
    path.display().to_string()
}
