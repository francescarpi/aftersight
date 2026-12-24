//! A changed picture: before and after next to each other, or one over the other with a slider.

use std::sync::Arc;

use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, Painter, Rect, Sense, Stroke, StrokeKind, TextureHandle,
    TextureOptions, TextureWrapMode, Ui, Vec2, pos2, vec2,
};

use crate::app::{App, ImageMode};
use crate::images::{Images, Side};
use crate::theme::{self, pal};
use crate::worker::LoadedDiff;

const PAD: f32 = 20.0;
/// Room for the caption over a picture.
const CAPTION_H: f32 = 30.0;
/// Pictures smaller than this are enlarged, up to about this size.
const SMALL: f32 = 128.0;
/// Side of a square of the board behind transparent pictures.
const SQUARE: f32 = 8.0;

/// The pictures on screen, in the graphics card.
pub struct Textures {
    of: Arc<LoadedDiff>,
    old: Option<TextureHandle>,
    new: Option<TextureHandle>,
    board: TextureHandle,
}

impl Textures {
    fn new(ctx: &egui::Context, of: &Arc<LoadedDiff>, images: &Images) -> Self {
        let load = |name: &str, side: &Side| {
            let picture = side.as_ref()?.as_ref().ok()?;
            // Small pictures are enlarged: their pixels stay sharp.
            let options = TextureOptions { magnification: egui::TextureFilter::Nearest, ..TextureOptions::LINEAR };
            Some(ctx.load_texture(name, picture.pixels.clone(), options))
        };
        // Grays between the background and the text: black and white pictures show on both.
        let p = pal();
        let (a, b) = if p.dark { (0.30, 0.38) } else { (0.10, 0.18) };
        let (a, b) = (p.bg.lerp_to_gamma(p.text, a), p.bg.lerp_to_gamma(p.text, b));
        let options = TextureOptions { wrap_mode: TextureWrapMode::Repeat, ..TextureOptions::NEAREST };
        let board = ctx.load_texture("board", ColorImage::new([2, 2], vec![a, b, b, a]), options);
        Textures { of: of.clone(), old: load("before", &images.old), new: load("after", &images.new), board }
    }
}

pub fn show(app: &mut App, ui: &mut Ui, loaded: &Arc<LoadedDiff>, images: &Images) {
    let textures = match app.textures.take() {
        Some(t) if Arc::ptr_eq(&t.of, loaded) => t,
        _ => Textures::new(ui.ctx(), loaded, images),
    };
    let area = ui.available_rect_before_wrap().shrink(PAD);
    let old = ("Before", &images.old, &textures.old, pal().del);
    let new = ("After", &images.new, &textures.new, pal().add);
    if images.both() && app.image_mode == ImageMode::Slider {
        slider(app, ui, area, images, &textures);
    } else {
        // Both at the same scale, so a change of size shows.
        let sides: Vec<_> = [old, new].into_iter().filter(|(_, side, ..)| side.is_some()).collect();
        let n = sides.len() as f32;
        let w = (area.width() - PAD * (n - 1.0)) / n;
        let room = vec2(w, area.height() - CAPTION_H);
        let scale = scale(images, room);
        for (i, (name, side, texture, color)) in sides.into_iter().enumerate() {
            let column = Rect::from_min_size(area.min + vec2(i as f32 * (w + PAD), 0.0), vec2(w, area.height()));
            let painter = ui.painter().with_clip_rect(column.expand(1.0));
            let body = column.with_min_y(column.top() + CAPTION_H);
            match (side, texture) {
                (Some(Ok(picture)), Some(texture)) => {
                    let size = vec2(picture.width as f32, picture.height as f32) * scale;
                    let rect = Rect::from_min_size(body.min, size);
                    caption(&painter, column, name, &picture.describe(), color);
                    paint(&painter, rect, texture, &textures.board);
                    painter.rect_stroke(rect, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Outside);
                }
                (Some(Err(e)), _) => {
                    caption(&painter, column, name, "", color);
                    let text = format!("Cannot be shown: {e}");
                    let galley = painter.layout(text, theme::ui_font(13.0), pal().muted, w);
                    painter.galley(body.min + vec2(0.0, 8.0), galley, pal().muted);
                }
                _ => {}
            }
        }
    }
    app.textures = Some(textures);
}

/// One over the other: the old one to the left of a line that follows the mouse when dragged.
fn slider(app: &mut App, ui: &mut Ui, area: Rect, images: &Images, textures: &Textures) {
    let (Some(Ok(old)), Some(Ok(new)), Some(old_texture), Some(new_texture)) =
        (&images.old, &images.new, &textures.old, &textures.new)
    else {
        return;
    };
    let scale = scale(images, vec2(area.width(), area.height() - CAPTION_H));
    let size = |p: &crate::images::Picture| vec2(p.width as f32, p.height as f32) * scale;
    let both = size(old).max(size(new));
    let rect = Rect::from_min_size(pos2(area.center().x - both.x / 2.0, area.top() + CAPTION_H), both);

    // A wider place to grab than a narrow picture.
    let resp = ui
        .interact(rect.expand(12.0), ui.scope_id().with("image-slider"), Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
    if let Some(at) = resp.interact_pointer_pos() {
        app.image_split = ((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
    }
    let x = rect.left() + rect.width() * app.image_split;

    let painter = ui.painter();
    for (picture, texture, color, part) in [
        (old, old_texture, pal().del, rect.expand(1.0).with_max_x(x)),
        (new, new_texture, pal().add, rect.expand(1.0).with_min_x(x)),
    ] {
        let painter = painter.with_clip_rect(part.intersect(painter.clip_rect()));
        let whole = Rect::from_min_size(rect.min, size(picture));
        paint(&painter, whole, texture, &textures.board);
        painter.rect_stroke(whole, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Outside);
    }
    painter.vline(x, rect.y_range(), Stroke::new(2.0, pal().accent));
    painter.circle(pos2(x, rect.center().y), 7.0, pal().accent, Stroke::new(2.0, pal().on_accent));

    let half = area.width() / 2.0 - PAD / 2.0;
    let left = Rect::from_min_size(area.min, vec2(half, CAPTION_H));
    caption(&painter.with_clip_rect(left), left, "Before", &old.describe(), pal().del);
    let right = left.translate(vec2(half + PAD, 0.0));
    let w = caption_width(painter, "After", &new.describe());
    let right = right.with_min_x((right.right() - w).max(right.left()));
    caption(&painter.with_clip_rect(right), right, "After", &new.describe(), pal().add);
}

/// Points per pixel at which every version fits in `room`: never enlarged, unless they are tiny.
fn scale(images: &Images, room: Vec2) -> f32 {
    let size = images.shown().fold(Vec2::splat(1.0), |s, p| s.max(vec2(p.width as f32, p.height as f32)));
    let enlarged = (SMALL / size.max_elem()).floor().max(1.0);
    (room.x / size.x).min(room.y / size.y).clamp(0.001, enlarged)
}

fn paint(painter: &Painter, rect: Rect, texture: &TextureHandle, board: &TextureHandle) {
    let squares = rect.size() / (SQUARE * 2.0);
    painter.image(board.id(), rect, Rect::from_min_size(pos2(0.0, 0.0), squares), Color32::WHITE);
    painter.image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

const CAPTION_GAP: f32 = 10.0;

fn caption(painter: &Painter, column: Rect, name: &str, detail: &str, color: Color32) {
    let at = column.min + vec2(0.0, 10.0);
    let name = painter.text(at, Align2::LEFT_CENTER, name, theme::ui_font(13.0), color);
    painter.text(pos2(name.right() + CAPTION_GAP, at.y), Align2::LEFT_CENTER, detail, theme::ui_font(12.0), pal().muted);
}

fn caption_width(painter: &Painter, name: &str, detail: &str) -> f32 {
    let width = |s: &str, size| painter.layout_no_wrap(s.to_owned(), theme::ui_font(size), pal().text).size().x;
    width(name, 13.0) + CAPTION_GAP + width(detail, 12.0) + 1.0
}
