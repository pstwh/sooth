use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use base64::Engine;
use sooth_api::Host;
use sooth_api::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions, Vec2, vec2};

use crate::document::Document;
use crate::render::Textures;

const MAX_SIDE: u32 = 2048;

enum Slot {
    Loading,
    Ready(TextureHandle, Vec2),
    Failed,
    Unresolved(Instant),
}

const RETRY_UNRESOLVED: Duration = Duration::from_secs(2);

pub enum Source {
    DataUrl(String),
    File(PathBuf),
}

type Decoded = (String, Option<(ColorImage, Vec2)>);

pub struct ImageStore {
    slots: HashMap<String, Slot>,
    tx: Sender<Decoded>,
    rx: Receiver<Decoded>,
    ctx: Option<egui::Context>,
}

impl Default for ImageStore {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            slots: HashMap::new(),
            tx,
            rx,
            ctx: None,
        }
    }
}

fn decode_bytes(bytes: &[u8]) -> Option<(ColorImage, Vec2)> {
    let image = image::load_from_memory(bytes).ok()?;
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

fn decode(source: Source) -> Option<(ColorImage, Vec2)> {
    match source {
        Source::DataUrl(url) => {
            let (_, data) = url.split_once("base64,")?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data.trim().as_bytes())
                .ok()?;
            decode_bytes(&bytes)
        }
        Source::File(path) => decode_bytes(&std::fs::read(path).ok()?),
    }
}

impl ImageStore {
    pub fn clear(&mut self) {
        self.slots.clear();
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        while let Ok((id, result)) = self.rx.try_recv() {
            let slot = match result {
                Some((image, natural)) => {
                    let handle = ctx.load_texture(format!("excalidraw-{id}"), image, TextureOptions::LINEAR);
                    Slot::Ready(handle, natural)
                }
                None => Slot::Failed,
            };
            self.slots.insert(id, slot);
        }
    }

    pub fn get(&self, id: &str) -> Option<(TextureId, Vec2)> {
        match self.slots.get(id) {
            Some(Slot::Ready(handle, natural)) => Some((handle.id(), *natural)),
            _ => None,
        }
    }

    pub fn natural_size(&self, id: &str) -> Option<Vec2> {
        self.get(id).map(|(_, size)| size)
    }

    pub fn requested(&self, id: &str) -> bool {
        match self.slots.get(id) {
            Some(Slot::Unresolved(since)) => since.elapsed() < RETRY_UNRESOLVED,
            Some(_) => true,
            None => false,
        }
    }

    pub fn preload(&mut self, id: &str, source: Source) {
        let Some(ctx) = self.ctx.clone() else {
            return;
        };
        self.slots.remove(id);
        self.request(id, Some(source), &ctx);
    }

    pub fn request(&mut self, id: &str, source: Option<Source>, ctx: &egui::Context) {
        if self.requested(id) {
            return;
        }
        let Some(source) = source else {
            self.slots.insert(id.to_string(), Slot::Unresolved(Instant::now()));
            ctx.request_repaint_after(RETRY_UNRESOLVED);
            return;
        };
        self.slots.insert(id.to_string(), Slot::Loading);
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            let result = decode(source);
            let _ = tx.send((id, result));
            ctx.request_repaint();
        });
    }
}

pub fn source_for(document: &Document, file_id: &str, drawing: &Path, host: &dyn Host) -> Option<Source> {
    if let Some(url) = document
        .scene
        .files
        .get(file_id)
        .and_then(|f| f.get("dataURL"))
        .and_then(|v| v.as_str())
    {
        return Some(Source::DataUrl(url.to_string()));
    }
    let link = document.embedded_link(file_id)?;
    let path = host.resolve_link(&link, drawing)?;
    Some(Source::File(host.vault_root().join(path)))
}

pub struct Resolver<'a> {
    pub store: &'a mut ImageStore,
    pub document: &'a Document,
    pub drawing: &'a Path,
    pub host: &'a dyn Host,
    pub ctx: &'a egui::Context,
}

impl Textures for Resolver<'_> {
    fn texture(&mut self, file_id: &str) -> Option<(TextureId, Vec2)> {
        if !self.store.requested(file_id) {
            let source = source_for(self.document, file_id, self.drawing, self.host);
            self.store.request(file_id, source, self.ctx);
        }
        self.store.get(file_id)
    }
}
