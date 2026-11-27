use egui::{
    Color32, ColorImage, Context, CornerRadius, Id, Painter, Rect, Stroke, StrokeKind, TextureHandle, TextureId, pos2,
};

use crate::theme::Palette;

const STRIPE_TILE: usize = 14;

fn stripes_key(dark: bool) -> Id {
    Id::unique(("sooth-stripes", dark))
}

fn stripes_image(dark: bool) -> ColorImage {
    let size = STRIPE_TILE;
    let alpha = if dark { 9 } else { 11 };
    let pixels = (0..size * size)
        .map(|i| {
            let (x, y) = (i % size, i / size);
            if (x + y) % size == 0 {
                if dark {
                    Color32::from_white_alpha(alpha)
                } else {
                    Color32::from_black_alpha(alpha)
                }
            } else {
                Color32::TRANSPARENT
            }
        })
        .collect();
    ColorImage::new([size, size], pixels)
}

pub struct GlassTextures {
    _handles: Vec<TextureHandle>,
}

pub fn install(ctx: &Context) -> GlassTextures {
    let options = egui::TextureOptions {
        wrap_mode: egui::TextureWrapMode::Repeat,
        ..egui::TextureOptions::NEAREST
    };
    let light = ctx.load_texture("stripes-light", stripes_image(false), options);
    let dark = ctx.load_texture("stripes-dark", stripes_image(true), options);
    ctx.data_mut(|d| {
        d.insert_temp(stripes_key(false), light.id());
        d.insert_temp(stripes_key(true), dark.id());
    });
    GlassTextures {
        _handles: vec![light, dark],
    }
}

fn texture(ctx: &Context, id: Id) -> Option<TextureId> {
    ctx.data(|d| d.get_temp::<TextureId>(id))
}

pub fn wallpaper(painter: &Painter, rect: Rect, palette: &Palette) {
    painter.rect_filled(rect, 0, palette.window);
    if let Some(id) = texture(painter.ctx(), stripes_key(palette.dark)) {
        let tile = STRIPE_TILE as f32;
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(rect.width() / tile, rect.height() / tile));
        painter.image(id, rect, uv, Color32::WHITE);
    }
}

pub fn sheen_shape(
    _ctx: &Context,
    _rect: Rect,
    _radius: impl Into<CornerRadius>,
    _strength: f32,
) -> Option<egui::Shape> {
    None
}

pub fn sheen(_painter: &Painter, _rect: Rect, _radius: impl Into<CornerRadius>, _strength: f32) {}

pub fn rim(painter: &Painter, rect: Rect, radius: impl Into<CornerRadius> + Copy, palette: &Palette) {
    painter.rect_stroke(rect, radius, Stroke::new(1.0, palette.rim), StrokeKind::Inside);
}

pub fn panel(painter: &Painter, rect: Rect, radius: u8, fill: Color32, palette: &Palette, shadow: bool) {
    if shadow {
        painter.add(palette.card_shadow().as_shape(rect, radius));
    }
    painter.rect_filled(rect, radius, fill);
    rim(painter, rect, radius, palette);
}

pub fn card(painter: &Painter, rect: Rect, radius: u8, palette: &Palette) {
    panel(painter, rect, radius, palette.surface, palette, true);
}
