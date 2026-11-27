use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use sooth_api::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions, Vec2, vec2};

const MAX_SIDE: u32 = 1600;

pub const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

enum Slot {
    Loading,
    Ready(TextureHandle, Vec2),
    Failed,
}

type Decoded = (String, Option<ColorImage>, Vec2);

pub struct ImageStore {
    slots: HashMap<String, Slot>,
    tx: Sender<Decoded>,
    rx: Receiver<Decoded>,
}

impl Default for ImageStore {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            slots: HashMap::new(),
            tx,
            rx,
        }
    }
}

pub fn is_image(path: &str) -> bool {
    let lower = path.to_lowercase();
    IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(&format!(".{ext}")))
}

fn decode(path: &PathBuf) -> Option<(ColorImage, Vec2)> {
    let bytes = std::fs::read(path).ok()?;
    let image = image::load_from_memory(&bytes).ok()?;
    let natural = vec2(image.width() as f32, image.height() as f32);
    let image = if image.width() > MAX_SIDE || image.height() > MAX_SIDE {
        image.thumbnail(MAX_SIDE, MAX_SIDE)
    } else {
        image
    };
    let rgba = image.to_rgba8();
    Some((
        ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()),
        natural,
    ))
}

impl ImageStore {
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, image, natural)) = self.rx.try_recv() {
            let slot = match image {
                Some(image) => Slot::Ready(
                    ctx.load_texture(format!("canvas-{key}"), image, TextureOptions::LINEAR),
                    natural,
                ),
                None => Slot::Failed,
            };
            self.slots.insert(key, slot);
        }
    }

    pub fn failed(&self, key: &str) -> bool {
        matches!(self.slots.get(key), Some(Slot::Failed))
    }

    pub fn get(&mut self, key: &str, absolute: PathBuf, ctx: &egui::Context) -> Option<(TextureId, Vec2)> {
        match self.slots.get(key) {
            Some(Slot::Ready(handle, size)) => return Some((handle.id(), *size)),
            Some(_) => return None,
            None => {}
        }
        self.slots.insert(key.to_string(), Slot::Loading);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let key = key.to_string();
        std::thread::spawn(move || {
            let (image, natural) = match decode(&absolute) {
                Some((image, natural)) => (Some(image), natural),
                None => (None, Vec2::ZERO),
            };
            let _ = tx.send((key, image, natural));
            ctx.request_repaint();
        });
        None
    }
}

pub fn fit_rect(container: egui::Rect, natural: Vec2) -> egui::Rect {
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return container;
    }
    let scale = (container.width() / natural.x).min(container.height() / natural.y);
    egui::Rect::from_center_size(container.center(), natural * scale)
}

pub fn cover_uv(container: egui::Rect, natural: Vec2) -> egui::Rect {
    let full = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    if natural.x <= 0.0 || natural.y <= 0.0 {
        return full;
    }
    let container_ratio = container.width() / container.height().max(1.0);
    let image_ratio = natural.x / natural.y;
    if image_ratio > container_ratio {
        let width = container_ratio / image_ratio;
        egui::Rect::from_min_max(egui::pos2(0.5 - width / 2.0, 0.0), egui::pos2(0.5 + width / 2.0, 1.0))
    } else {
        let height = image_ratio / container_ratio;
        egui::Rect::from_min_max(egui::pos2(0.0, 0.5 - height / 2.0), egui::pos2(1.0, 0.5 + height / 2.0))
    }
}
