pub mod config;
pub use excalidraw_format::{document, elbow, fractional, lzstring, scene};

pub mod editor;
pub mod images;
pub mod merge;
pub mod moment;
pub mod render;
pub mod review;
pub mod snap;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::SystemTime;

use sooth_api::egui::{self, Align2, CursorIcon, Rect, Sense, Stroke, StrokeKind, Ui, vec2};
use sooth_api::{
    Command, CommandContext, EmbedRequest, FileHandler, FileView, Host, Manifest, MergeOutcome, Plugin, PreviewRequest,
    icons, theme, widgets,
};

use crate::config::{Config, Settings};
use crate::document::{Document, Format};
use crate::editor::{Editor, spawn_load};
use crate::images::{ImageStore, Resolver};
use crate::render::{Camera, Context as RenderContext};

enum PreviewState {
    Loading(Receiver<Result<Document, String>>),
    Ready(Box<Document>),
    Failed(String),
}

struct Preview {
    modified: Option<SystemTime>,
    state: PreviewState,
    images: ImageStore,
}

#[derive(Default)]
pub struct ExcalidrawPlugin {
    settings: Option<Settings>,
    previews: HashMap<PathBuf, Preview>,
    keyed: HashMap<String, Preview>,
    draft: Option<Config>,
    markdown_drawings: HashMap<PathBuf, (Option<std::time::SystemTime>, bool)>,
}

sooth_api::export_plugin!(ExcalidrawPlugin::default());

impl ExcalidrawPlugin {
    fn is_markdown_drawing(&mut self, path: &Path, host: &mut dyn Host) -> bool {
        let modified = host.modified(path);
        if let Some((stamp, value)) = self.markdown_drawings.get(path)
            && *stamp == modified
        {
            return *value;
        }
        let value = host
            .read_string(path)
            .is_ok_and(|c| document::has_frontmatter_key(&c, "excalidraw-plugin"));
        self.markdown_drawings.insert(path.to_path_buf(), (modified, value));
        value
    }
}

fn ensure_suffix(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".excalidraw.md") || lower.ends_with(".excalidraw")
}

impl ExcalidrawPlugin {
    fn settings(&mut self, host: &dyn Host) -> &mut Settings {
        self.settings.get_or_insert_with(|| Settings::load(host))
    }

    fn config(&mut self, host: &dyn Host) -> Config {
        self.settings(host).effective()
    }

    fn template_document(&self, config: &Config, host: &dyn Host) -> Option<Document> {
        let template = config.template_path.trim();
        if template.is_empty() {
            return None;
        }
        let candidates = [PathBuf::from(template), PathBuf::from(format!("{template}.md"))];
        let path = candidates.into_iter().find(|p| host.exists(p))?;
        let content = host.read_string(&path).ok()?;
        Document::parse(&content, Format::for_path(&path)).ok()
    }

    fn create_drawing(&mut self, context: &CommandContext, host: &mut dyn Host) -> Option<PathBuf> {
        let config = self.config(host);
        let folder = context
            .folder
            .clone()
            .unwrap_or_else(|| PathBuf::from(config.folder.trim().trim_matches('/')));
        let name = format!(
            "{}{}",
            config.prefix,
            moment::format(&config.date_format, &chrono::Local::now())
        );
        let (stem, extension) = if config.use_excalidraw_extension {
            (format!("{name}.excalidraw"), "md")
        } else {
            (name, "md")
        };
        let path = host.unique_path(&folder, &stem, extension);
        let mut document = Document::empty(Format::Markdown);
        if let Some(template) = self.template_document(&config, host) {
            document.scene = template.scene;
            document.embedded = template.embedded;
            for element in document.scene.elements.iter_mut() {
                element.index = None;
            }
        }
        let content = document.serialize(config.compress);
        match host.write(&path, content.as_bytes()) {
            Ok(()) => Some(path),
            Err(err) => {
                host.error(&format!("Não foi possível criar o desenho: {err}"));
                None
            }
        }
    }

    fn preview_ui(&mut self, ui: &mut Ui, request: &EmbedRequest, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let modified = host.modified(&request.path);
        let stale = self.previews.get(&request.path).is_none_or(|p| p.modified != modified);
        if stale {
            let absolute = host.vault_root().join(&request.path);
            self.previews.insert(
                request.path.clone(),
                Preview {
                    modified,
                    state: PreviewState::Loading(spawn_load(absolute, Format::for_path(&request.path))),
                    images: ImageStore::default(),
                },
            );
        }
        let Some(preview) = self.previews.get_mut(&request.path) else {
            return;
        };
        poll_preview(preview, ui);
        let available = ui.available_width();
        let width = request.width.unwrap_or(available.min(600.0)).min(available).max(80.0);
        let height = request
            .height
            .unwrap_or((width * preview_aspect(preview) + 24.0).clamp(80.0, 800.0));
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        paint_preview(ui, rect, preview, &request.path, host);
        let painter = ui.painter_at(rect);
        let stroke = if response.hovered() {
            Stroke::new(1.5, palette.accent)
        } else {
            Stroke::new(1.0, palette.separator)
        };
        painter.rect_stroke(rect, 8, stroke, StrokeKind::Inside);
        if response.hovered() {
            let badge = Rect::from_min_size(rect.right_top() + vec2(-34.0, 6.0), vec2(28.0, 22.0));
            painter.rect_filled(badge, 6, palette.surface);
            painter.text(
                badge.center(),
                Align2::CENTER_CENTER,
                icons::PEN_NIB,
                theme::regular(14.0),
                palette.accent,
            );
        }
        let response = response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Abrir no Excalidraw");
        if response.clicked() {
            let new_tab = ui.input(|i| i.modifiers.command);
            host.open(&request.path, new_tab);
        }
    }

    fn preview_bytes(&mut self, ui: &mut Ui, request: &PreviewRequest, host: &mut dyn Host) -> bool {
        let name = request
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let is_drawing = ensure_suffix(&name)
            || (name.to_lowercase().ends_with(".md")
                && document::has_frontmatter_key(&String::from_utf8_lossy(&request.data), "excalidraw-plugin"));
        if !is_drawing {
            return false;
        }
        let palette = theme::Palette::of(ui.ctx());
        if !self.keyed.contains_key(&request.key) {
            let data = request.data.clone();
            let format = Format::for_path(&request.path);
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(Document::parse(&String::from_utf8_lossy(&data), format));
            });
            if self.keyed.len() > 24 {
                self.keyed.clear();
            }
            self.keyed.insert(
                request.key.clone(),
                Preview {
                    modified: None,
                    state: PreviewState::Loading(rx),
                    images: ImageStore::default(),
                },
            );
        }
        let Some(preview) = self.keyed.get_mut(&request.key) else {
            return true;
        };
        poll_preview(preview, ui);
        let width = request.width.min(ui.available_width()).max(80.0);
        let height = (width * preview_aspect(preview) + 24.0).clamp(80.0, request.max_height.max(80.0));
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if ui.is_rect_visible(rect) {
            paint_preview(ui, rect, preview, &request.path, host);
            ui.painter_at(rect)
                .rect_stroke(rect, 8, Stroke::new(1.0, palette.separator), StrokeKind::Inside);
        }
        true
    }
}

fn poll_preview(preview: &mut Preview, ui: &Ui) {
    if let PreviewState::Loading(rx) = &preview.state {
        match rx.try_recv() {
            Ok(Ok(document)) => preview.state = PreviewState::Ready(Box::new(document)),
            Ok(Err(err)) => preview.state = PreviewState::Failed(err),
            Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint(),
            Err(_) => preview.state = PreviewState::Failed("Falha ao carregar".into()),
        }
    }
}

fn preview_aspect(preview: &Preview) -> f32 {
    match &preview.state {
        PreviewState::Ready(document) => render::scene_bounds(&document.scene)
            .map(|b| ((b.3 - b.1).max(1.0) / (b.2 - b.0).max(1.0)) as f32)
            .unwrap_or(0.5),
        _ => 0.5,
    }
}

fn paint_preview(ui: &Ui, rect: Rect, preview: &mut Preview, drawing: &Path, host: &dyn Host) {
    let palette = theme::Palette::of(ui.ctx());
    let painter = ui.painter_at(rect);
    match &preview.state {
        PreviewState::Ready(document) => {
            let bounds = render::scene_bounds(&document.scene);
            let dark = document.scene.is_dark();
            painter.rect_filled(rect, 8, render::canvas_background(&document.scene, dark));
            let camera = match bounds {
                Some(b) => Camera::fit(b, rect, 12.0, 2.0),
                None => Camera {
                    origin: rect.center(),
                    zoom: 1.0,
                },
            };
            let render_ctx = RenderContext {
                camera,
                dark,
                clip: rect,
                hidden: HashSet::new(),
            };
            let ctx = ui.ctx().clone();
            preview.images.poll(&ctx);
            let mut resolver = Resolver {
                store: &mut preview.images,
                document,
                drawing,
                host,
                ctx: &ctx,
            };
            render::draw_scene(&painter, &document.scene, &render_ctx, &mut resolver);
            if bounds.is_none() {
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    "Desenho vazio",
                    theme::medium(13.0),
                    palette.text_tertiary,
                );
            }
        }
        PreviewState::Loading(_) => {
            painter.rect_filled(rect, 8, palette.fill);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Carregando desenho…",
                theme::medium(13.0),
                palette.text_secondary,
            );
        }
        PreviewState::Failed(err) => {
            painter.rect_filled(rect, 8, palette.red_soft);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                format!("{} {err}", icons::WARNING),
                theme::medium(12.5),
                palette.red,
            );
        }
    }
}

fn text_row(ui: &mut Ui, title: &str, detail: &str, value: &mut String) -> bool {
    let mut changed = false;
    widgets::form_row(ui, title, detail, |ui| {
        changed = widgets::text_field(ui, title, value, "", 220.0).changed();
    });
    changed
}

fn toggle_row(ui: &mut Ui, title: &str, detail: &str, value: &mut bool) -> bool {
    let mut changed = false;
    widgets::form_row(ui, title, detail, |ui| {
        changed = widgets::toggle(ui, value).changed();
    });
    changed
}

impl Plugin for ExcalidrawPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "excalidraw".into(),
            name: "Excalidraw".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: "Desenhos Excalidraw compatíveis com o plugin do Obsidian (.excalidraw.md e .excalidraw)"
                .into(),
            author: "sooth".into(),
        }
    }

    fn load(&mut self, host: &mut dyn Host) {
        self.settings = Some(Settings::load(host));
    }

    fn file_handlers(&self) -> Vec<FileHandler> {
        vec![FileHandler {
            id: "excalidraw".into(),
            label: "Excalidraw".into(),
            icon: icons::PEN_NIB.into(),
            suffixes: vec![".excalidraw.md".into(), ".excalidraw".into()],
            frontmatter_keys: vec!["excalidraw-plugin".into()],
        }]
    }

    fn open_file(&mut self, _handler: &str, path: &Path, host: &mut dyn Host) -> Option<Box<dyn FileView>> {
        let config = self.config(host);
        Some(Box::new(Editor::open(path, config, host)))
    }

    fn commands(&self) -> Vec<Command> {
        vec![
            Command {
                id: "excalidraw:new".into(),
                name: "Novo desenho Excalidraw".into(),
                icon: icons::PEN_NIB.into(),
                shortcut: None,
                in_new_menu: true,
                in_ribbon: true,
            },
            Command {
                id: "excalidraw:new-embed".into(),
                name: "Novo desenho Excalidraw e inserir na nota".into(),
                icon: icons::PEN_NIB.into(),
                shortcut: None,
                in_new_menu: false,
                in_ribbon: false,
            },
        ]
    }

    fn run_command(&mut self, id: &str, context: &CommandContext, host: &mut dyn Host) {
        match id {
            "excalidraw:new" => {
                if let Some(path) = self.create_drawing(context, host) {
                    host.open(&path, false);
                }
            }
            "excalidraw:new-embed" => {
                let active = host.active_file();
                let context = CommandContext {
                    folder: context.folder.clone(),
                    file: context.file.clone(),
                };
                if let Some(path) = self.create_drawing(&context, host) {
                    let from = active.clone().unwrap_or_else(|| path.clone());
                    let link = host.link_text(&path, &from);
                    if active.is_some() && !host.insert_at_cursor(&format!("![[{link}]]")) {
                        host.notify("Abra uma nota para inserir o desenho");
                    }
                    host.open(&path, true);
                }
            }
            _ => {}
        }
    }

    fn embed(&mut self, ui: &mut Ui, request: &EmbedRequest, host: &mut dyn Host) -> bool {
        let name = request
            .path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let is_drawing = ensure_suffix(&name)
            || (name.to_lowercase().ends_with(".md") && self.is_markdown_drawing(&request.path, host));
        if !is_drawing {
            return false;
        }
        self.preview_ui(ui, request, host);
        true
    }

    fn merge(
        &mut self,
        path: &Path,
        base: Option<&[u8]>,
        ours: &[u8],
        theirs: &[u8],
        _host: &mut dyn Host,
    ) -> Option<Result<MergeOutcome, String>> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let is_drawing = ensure_suffix(&name)
            || (name.to_lowercase().ends_with(".md")
                && document::has_frontmatter_key(&String::from_utf8_lossy(ours), "excalidraw-plugin"));
        if !is_drawing {
            return None;
        }
        Some(merge::merge_documents(path, base, ours, theirs))
    }

    fn preview(&mut self, ui: &mut Ui, request: &PreviewRequest, host: &mut dyn Host) -> bool {
        self.preview_bytes(ui, request, host)
    }

    fn has_settings(&self) -> bool {
        true
    }

    fn settings_ui(&mut self, ui: &mut Ui, host: &mut dyn Host) {
        let palette = theme::Palette::of(ui.ctx());
        let settings = self.settings(host).clone();
        let effective = settings.effective();
        let draft = self.draft.get_or_insert_with(|| effective.clone());
        let source = if settings.has_obsidian {
            "Valores padrão lidos de .obsidian/plugins/obsidian-excalidraw-plugin/data.json. Alterações aqui ficam salvas só no sooth."
        } else {
            "Nenhuma configuração do plugin do Obsidian encontrada neste vault: usando os padrões do Excalidraw."
        };
        ui.label(
            egui::RichText::new(source)
                .font(theme::regular(12.0))
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        let mut changed = false;
        widgets::group(ui, |ui| {
            changed |= text_row(
                ui,
                "Pasta dos desenhos",
                "Onde novos desenhos são criados",
                &mut draft.folder,
            );
            changed |= text_row(ui, "Prefixo do nome", "Ex.: \"Drawing \"", &mut draft.prefix);
            changed |= text_row(
                ui,
                "Formato da data",
                "Formato do moment.js, ex.: YYYY-MM-DD HH.mm.ss",
                &mut draft.date_format,
            );
            changed |= text_row(
                ui,
                "Modelo",
                "Desenho usado como base para novos desenhos",
                &mut draft.template_path,
            );
            changed |= toggle_row(
                ui,
                "Comprimir dados",
                "Salva o desenho como compressed-json, igual ao Obsidian",
                &mut draft.compress,
            );
            changed |= toggle_row(
                ui,
                "Extensão .excalidraw.md",
                "Desativado cria apenas .md com o frontmatter do Excalidraw",
                &mut draft.use_excalidraw_extension,
            );
            changed |= toggle_row(
                ui,
                "Seguir tema escuro",
                "Mostra a tela do desenho no tema escuro quando o sooth estiver escuro",
                &mut draft.dark_canvas,
            );
        });
        let draft = draft.clone();
        if changed {
            let base = &settings.obsidian;
            let pick_text = |value: &String, base: &String| (value != base).then(|| value.clone());
            let pick_bool = |value: bool, base: bool| (value != base).then_some(value);
            let overrides = config::Overrides {
                folder: pick_text(&draft.folder, &base.folder),
                compress: pick_bool(draft.compress, base.compress),
                prefix: pick_text(&draft.prefix, &base.prefix),
                date_format: pick_text(&draft.date_format, &base.date_format),
                use_excalidraw_extension: pick_bool(draft.use_excalidraw_extension, base.use_excalidraw_extension),
                template_path: pick_text(&draft.template_path, &base.template_path),
                dark_canvas: pick_bool(draft.dark_canvas, base.dark_canvas),
                toolbar_pinned: config::Settings::load(host).overrides.toolbar_pinned,
            };
            let settings = self.settings(host);
            settings.overrides = overrides;
            let snapshot = settings.clone();
            snapshot.save(host);
        }
        ui.add_space(8.0);
        let example = format!(
            "Próximo desenho: {}/{}{}{}",
            draft.folder.trim_matches('/'),
            draft.prefix,
            moment::format(&draft.date_format, &chrono::Local::now()),
            if draft.use_excalidraw_extension {
                ".excalidraw.md"
            } else {
                ".md"
            }
        );
        ui.label(
            egui::RichText::new(example)
                .font(theme::mono(12.0))
                .color(palette.text_secondary),
        );
        let customized = config::Overrides {
            toolbar_pinned: None,
            ..settings.overrides.clone()
        } != config::Overrides::default();
        if customized {
            ui.add_space(6.0);
            if widgets::Button::new("Voltar aos valores do Obsidian")
                .show(ui)
                .clicked()
            {
                let toolbar_pinned = config::Settings::load(host).overrides.toolbar_pinned;
                let settings = self.settings(host);
                settings.overrides = config::Overrides {
                    toolbar_pinned,
                    ..Default::default()
                };
                let snapshot = settings.clone();
                snapshot.save(host);
                self.draft = None;
            }
        }
    }

    fn file_event(&mut self, event: &sooth_api::FileEvent, _host: &mut dyn Host) {
        match event {
            sooth_api::FileEvent::Deleted(path) | sooth_api::FileEvent::Modified(path) => {
                self.previews.remove(path);
            }
            sooth_api::FileEvent::Renamed { from, .. } => {
                self.previews.remove(from);
            }
            sooth_api::FileEvent::Created(_) => {}
        }
        if let sooth_api::FileEvent::Modified(path) = event
            && path.ends_with(".obsidian/plugins/obsidian-excalidraw-plugin/data.json")
        {
            self.settings = None;
        }
    }
}
