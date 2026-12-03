use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex};

use egui::{Color32, ColorImage, TextureHandle, TextureOptions, Ui, Vec2, vec2};
use mermaid_rs_renderer::{LayoutConfig, Theme, compute_layout, parse_mermaid, render_svg};
use resvg::{tiny_skia, usvg};

use crate::i18n::t;
use crate::memo::{SharedCache, TextCache, key_of};

const RASTER_SCALE: f32 = 2.0;
const MAX_PIXELS: f32 = 4096.0;

pub enum Diagram {
    Pending,
    Image { image: ColorImage, size: Vec2 },
    Ready { texture: TextureHandle, size: Vec2 },
    Failed(String),
}

struct Job {
    source: String,
    dark: bool,
    background: Color32,
    slot: Arc<Mutex<Diagram>>,
    ctx: egui::Context,
}

static DIAGRAMS: SharedCache<Mutex<Diagram>> = LazyLock::new(|| Mutex::new(TextCache::new(48)));

static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
    let mut database = usvg::fontdb::Database::new();
    database.load_system_fonts();
    Arc::new(database)
});

static WORKER: LazyLock<Mutex<Sender<Job>>> = LazyLock::new(|| {
    let (sender, receiver) = channel::<Job>();
    std::thread::Builder::new()
        .name("mermaid".into())
        .spawn(move || {
            for job in receiver {
                let outcome = draw(&job.source, job.dark, job.background);
                *job.slot.lock().unwrap_or_else(|e| e.into_inner()) = match outcome {
                    Ok((image, size)) => Diagram::Image { image, size },
                    Err(error) => Diagram::Failed(error),
                };
                job.ctx.request_repaint();
            }
        })
        .expect("mermaid worker");
    Mutex::new(sender)
});

fn hex(color: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

fn theme(dark: bool, background: Color32) -> Theme {
    let mut theme = if dark { Theme::dark() } else { Theme::modern() };
    theme.font_family = Theme::modern().font_family;
    theme.background = hex(background);
    theme
}

pub fn svg(source: &str, dark: bool, background: Color32) -> Result<String, String> {
    let theme = theme(dark, background);
    std::panic::catch_unwind(|| {
        let parsed = parse_mermaid(source).map_err(|error| error.to_string())?;
        let config = LayoutConfig::default();
        let layout = compute_layout(&parsed.graph, &theme, &config);
        Ok(render_svg(&layout, &theme, &config))
    })
    .map_err(|_| t("markdown.diagram_failed").to_string())?
}

fn draw(source: &str, dark: bool, background: Color32) -> Result<(ColorImage, Vec2), String> {
    let svg = svg(source, dark, background)?;
    let options = usvg::Options {
        font_family: "DejaVu Sans".into(),
        fontdb: FONTS.clone(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg, &options).map_err(|error| error.to_string())?;
    let size = vec2(tree.size().width(), tree.size().height());
    if size.x < 1.0 || size.y < 1.0 {
        return Err(t("markdown.diagram_empty").into());
    }
    let scale = RASTER_SCALE.min(MAX_PIXELS / size.x.max(size.y));
    let width = (size.x * scale).ceil() as u32;
    let height = (size.y * scale).ceil() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or(t("markdown.diagram_too_large"))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let image = ColorImage::from_rgba_premultiplied([width as usize, height as usize], pixmap.data());
    Ok((image, size))
}

pub fn diagram(ui: &Ui, source: &str, dark: bool, background: Color32) -> Arc<Mutex<Diagram>> {
    let key = key_of((source, dark, background.to_array()));
    let mut cache = DIAGRAMS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(slot) = cache.get(key) {
        return slot;
    }
    let slot = Arc::new(Mutex::new(Diagram::Pending));
    cache.insert(key, slot.clone());
    drop(cache);
    let job = Job {
        source: source.to_string(),
        dark,
        background,
        slot: slot.clone(),
        ctx: ui.ctx().clone(),
    };
    if WORKER.lock().unwrap_or_else(|e| e.into_inner()).send(job).is_err() {
        *slot.lock().unwrap_or_else(|e| e.into_inner()) = Diagram::Failed(t("markdown.diagram_worker_stopped").into());
    }
    slot
}

pub fn texture(ui: &Ui, slot: &Mutex<Diagram>, key: u64) -> Result<Option<(TextureHandle, Vec2)>, String> {
    let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Diagram::Image { image, size } = &*state {
        let texture = ui
            .ctx()
            .load_texture(format!("mermaid-{key:016x}"), image.clone(), TextureOptions::LINEAR);
        *state = Diagram::Ready { texture, size: *size };
    }
    match &*state {
        Diagram::Pending | Diagram::Image { .. } => Ok(None),
        Diagram::Ready { texture, size } => Ok(Some((texture.clone(), *size))),
        Diagram::Failed(error) => Err(error.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_flowcharts_and_sequences() {
        let flow = "flowchart LR\n  C[Consumidor] -->|POST /v1| API\n  API --> DB[(Banco)]\n  API --> T{{Tópico}}\n";
        let (image, size) = draw(flow, false, Color32::WHITE).expect("flowchart");
        assert!(size.x > 100.0 && size.y > 20.0);
        assert_eq!(image.size[0], (size.x * RASTER_SCALE).ceil() as usize);
        let sequence = "sequenceDiagram\n  autonumber\n  participant C as Consumidor\n  C->>A: POST\n  A-->>C: 202\n";
        draw(sequence, true, Color32::BLACK).expect("sequence");
    }

    #[test]
    fn reports_invalid_diagrams() {
        assert!(draw("not a diagram at all", false, Color32::WHITE).is_err());
    }
}
