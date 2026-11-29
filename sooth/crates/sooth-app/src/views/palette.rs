use egui::{
    Align2, Color32, CursorIcon, Frame, Id, Key, Margin, Modifiers, RichText, ScrollArea, Sense, TextEdit, pos2, vec2,
};
use sooth_api::icons;
use sooth_api::theme::{self, Palette};
use sooth_vault::search::fuzzy_score;

use crate::app::App;
use crate::commands;

#[derive(Clone, PartialEq)]
pub enum Mode {
    Commands,
    Files,
    Templates,
    Move(String),
}

#[derive(Clone)]
pub struct PaletteState {
    pub mode: Mode,
    pub query: String,
    pub selected: usize,
    pub focus: bool,
    cache: Option<(Mode, String, u64, std::sync::Arc<Vec<Item>>)>,
}

#[derive(Clone)]
enum Entry {
    Builtin(&'static str),
    Plugin(usize, String),
    Page(usize, sooth_api::Panel),
    File(String),
    Alias(String),
    Create(String),
    Template(String),
    Folder(String),
}

struct Item {
    entry: Entry,
    icon: String,
    label: String,
    detail: String,
    score: i64,
}

impl PaletteState {
    fn new(mode: Mode) -> Self {
        Self {
            mode,
            query: String::new(),
            selected: 0,
            focus: true,
            cache: None,
        }
    }

    pub fn commands() -> Self {
        Self::new(Mode::Commands)
    }

    pub fn files() -> Self {
        Self::new(Mode::Files)
    }

    pub fn templates() -> Self {
        Self::new(Mode::Templates)
    }

    pub fn move_file(path: String) -> Self {
        Self::new(Mode::Move(path))
    }
}

fn cached_items(app: &App, state: &mut PaletteState) -> std::sync::Arc<Vec<Item>> {
    if state.mode == Mode::Commands {
        return std::sync::Arc::new(items(app, state));
    }
    let generation = app.vault.as_ref().map(|v| v.generation).unwrap_or(0);
    if let Some((mode, query, cached_generation, list)) = &state.cache
        && *mode == state.mode
        && *query == state.query
        && *cached_generation == generation
    {
        return list.clone();
    }
    let list = std::sync::Arc::new(items(app, state));
    state.cache = Some((state.mode.clone(), state.query.clone(), generation, list.clone()));
    list
}

fn items(app: &App, state: &PaletteState) -> Vec<Item> {
    let query = state.query.trim();
    let mut out = Vec::new();
    let Some(vault) = &app.vault else {
        return out;
    };
    match &state.mode {
        Mode::Commands => {
            for builtin in commands::BUILTINS {
                if let Some(score) = fuzzy_score(builtin.name, query) {
                    out.push(Item {
                        entry: Entry::Builtin(builtin.id),
                        icon: builtin.icon.to_string(),
                        label: builtin.name.to_string(),
                        detail: commands::shortcut_label(builtin.keys),
                        score,
                    });
                }
            }
            for (plugin, page) in app.plugins.all_pages() {
                let label = format!("Abrir {}", page.title);
                if let Some(score) = fuzzy_score(&label, query) {
                    out.push(Item {
                        icon: if page.icon.is_empty() {
                            icons::PUZZLE_PIECE.to_string()
                        } else {
                            page.icon.clone()
                        },
                        entry: Entry::Page(plugin, page),
                        label,
                        detail: String::new(),
                        score,
                    });
                }
            }
            for (plugin, command) in app.plugins.all_commands() {
                let plugin_name = app.plugins.plugins[plugin].manifest.name.clone();
                let label = format!("{plugin_name}: {}", command.name);
                if let Some(score) = fuzzy_score(&label, query) {
                    out.push(Item {
                        entry: Entry::Plugin(plugin, command.id.clone()),
                        icon: if command.icon.is_empty() {
                            icons::PUZZLE_PIECE.to_string()
                        } else {
                            command.icon.clone()
                        },
                        label,
                        detail: String::new(),
                        score,
                    });
                }
            }
            if query.is_empty() {
                out.sort_by_key(|i| i.label.clone());
                return out;
            }
        }
        Mode::Files => {
            if query.is_empty() {
                for (rank, path) in app
                    .recent
                    .iter()
                    .filter(|p| vault.files.contains_key(*p))
                    .take(12)
                    .enumerate()
                {
                    out.push(Item {
                        entry: Entry::File(path.clone()),
                        icon: icons::CLOCK.into(),
                        label: path.strip_suffix(".md").unwrap_or(path).to_string(),
                        detail: "recente".into(),
                        score: 1000 - rank as i64,
                    });
                }
                for path in vault.recent_files(30) {
                    if out.iter().any(|i| matches!(&i.entry, Entry::File(p) if *p == path)) {
                        continue;
                    }
                    out.push(Item {
                        entry: Entry::File(path.clone()),
                        icon: icons::FILE_TEXT.into(),
                        label: path.strip_suffix(".md").unwrap_or(&path).to_string(),
                        detail: String::new(),
                        score: 0,
                    });
                }
                return out;
            }
            for path in vault.files.keys() {
                let display = path.strip_suffix(".md").unwrap_or(path);
                let name_score = fuzzy_score(sooth_vault::name_of(display), query).map(|s| s + 500);
                let path_score = fuzzy_score(display, query);
                if let Some(score) = name_score.max(path_score) {
                    let bonus = if path.ends_with(".md") { 40 } else { 0 };
                    out.push(Item {
                        entry: Entry::File(path.clone()),
                        icon: if path.ends_with(".md") {
                            icons::FILE_TEXT.into()
                        } else {
                            icons::FILE.into()
                        },
                        label: display.to_string(),
                        detail: String::new(),
                        score: score + bonus,
                    });
                }
            }
            for (path, note) in &vault.notes {
                for alias in &note.meta.aliases {
                    if let Some(score) = fuzzy_score(alias, query) {
                        out.push(Item {
                            entry: Entry::Alias(path.clone()),
                            icon: icons::LINK_SIMPLE.into(),
                            label: alias.clone(),
                            detail: sooth_vault::stem_of(path).to_string(),
                            score,
                        });
                    }
                }
            }
            out.sort_by(|a, b| b.score.cmp(&a.score).then(a.label.len().cmp(&b.label.len())));
            out.truncate(80);
            let exact = out
                .iter()
                .any(|i| i.label.to_lowercase().ends_with(&query.to_lowercase()));
            if !exact {
                out.push(Item {
                    entry: Entry::Create(query.to_string()),
                    icon: icons::NOTE_PENCIL.into(),
                    label: format!("Criar \"{query}\""),
                    detail: "Shift+Enter".into(),
                    score: i64::MIN,
                });
            }
            return out;
        }
        Mode::Templates => {
            let templates = vault.template_files();
            if templates.is_empty() {
                return out;
            }
            for path in templates {
                if let Some(score) = fuzzy_score(sooth_vault::stem_of(&path), query) {
                    out.push(Item {
                        entry: Entry::Template(path.clone()),
                        icon: icons::STACK.into(),
                        label: sooth_vault::stem_of(&path).to_string(),
                        detail: String::new(),
                        score,
                    });
                }
            }
        }
        Mode::Move(source) => {
            let mut folders: Vec<String> = vec![String::new()];
            folders.extend(
                vault
                    .folders
                    .iter()
                    .filter(|f| !f.starts_with(source.as_str()))
                    .cloned(),
            );
            for folder in folders {
                let label = if folder.is_empty() {
                    "/".to_string()
                } else {
                    folder.clone()
                };
                if let Some(score) = fuzzy_score(&label, query) {
                    out.push(Item {
                        entry: Entry::Folder(folder),
                        icon: icons::FOLDER_SIMPLE.into(),
                        label,
                        detail: String::new(),
                        score,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then(a.label.cmp(&b.label)));
    out
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut state) = app.palette.take() else {
        return;
    };
    let palette = Palette::of(ctx);
    let list = cached_items(app, &mut state);
    if state.selected >= list.len() {
        state.selected = list.len().saturating_sub(1);
    }
    let mut chosen: Option<(Entry, bool, bool)> = None;
    let mut close = false;
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        close = true;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) && !list.is_empty() {
        state.selected = (state.selected + 1) % list.len();
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp)) && !list.is_empty() {
        state.selected = (state.selected + list.len() - 1) % list.len();
    }
    let shift_enter = ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter));
    let ctrl_enter = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
    let enter = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if shift_enter && state.mode == Mode::Files && !state.query.trim().is_empty() {
        chosen = Some((Entry::Create(state.query.trim().to_string()), false, true));
    } else if (enter || ctrl_enter)
        && let Some(item) = list.get(state.selected)
    {
        chosen = Some((item.entry.clone(), ctrl_enter, false));
    }
    let screen = ctx.content_rect();
    let width = 600.0f32.min(screen.width() - 40.0);
    let placeholder = match &state.mode {
        Mode::Commands => "Digite um comando…",
        Mode::Files => "Buscar arquivo… (Enter abre, Ctrl+Enter em nova aba, Shift+Enter cria)",
        Mode::Templates => "Escolha um modelo…",
        Mode::Move(_) => "Mover para a pasta…",
    };
    let modal = egui::Modal::new(Id::unique("palette"))
        .backdrop_color(palette.backdrop.gamma_multiply(0.6))
        .frame(Frame::NONE)
        .area(egui::Modal::default_area(Id::unique("palette-area")).anchor(Align2::CENTER_TOP, vec2(0.0, 80.0)))
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .corner_radius(14)
                .shadow(palette.sheet_shadow())
                .stroke(egui::Stroke::new(1.0, palette.separator))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(width);
                    let response = ui.add(
                        TextEdit::singleline(&mut state.query)
                            .hint_text(placeholder)
                            .font(theme::regular(15.0))
                            .frame(Frame::NONE)
                            .margin(Margin::symmetric(8, 8))
                            .desired_width(width),
                    );
                    if state.focus {
                        response.request_focus();
                        state.focus = false;
                    }
                    if response.changed() {
                        state.selected = 0;
                    }
                    ui.separator();
                    if list.is_empty() {
                        let message = match &state.mode {
                            Mode::Templates => {
                                "Nenhum modelo. Defina a pasta de modelos em Ajustes > Notas diárias e modelos."
                            }
                            _ => "Nada encontrado.",
                        };
                        ui.label(
                            RichText::new(message)
                                .font(theme::regular(13.0))
                                .color(palette.text_tertiary),
                        );
                        return;
                    }
                    let list_height = (list.len() as f32 * 32.0).min(420.0);
                    ScrollArea::vertical()
                        .max_height(420.0)
                        .min_scrolled_height(list_height)
                        .show(ui, |ui| {
                            for (index, item) in list.iter().enumerate() {
                                let selected = index == state.selected;
                                let (rect, row) =
                                    ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                                if selected {
                                    ui.painter().rect_filled(rect, 8, palette.accent_soft);
                                    ui.scroll_to_rect(rect, None);
                                } else if row.hovered() {
                                    ui.painter().rect_filled(rect, 8, palette.fill);
                                }
                                ui.painter().text(
                                    pos2(rect.min.x + 16.0, rect.center().y),
                                    Align2::CENTER_CENTER,
                                    &item.icon,
                                    theme::regular(14.0),
                                    if selected {
                                        palette.accent
                                    } else {
                                        palette.text_secondary
                                    },
                                );
                                let detail_width = if item.detail.is_empty() { 0.0 } else { 90.0 };
                                let is_file = matches!(item.entry, Entry::File(_));
                                let (name, folder) = match item.label.rsplit_once('/') {
                                    Some((folder, name)) if is_file => (name, folder),
                                    _ => (item.label.as_str(), ""),
                                };
                                let mut job = egui::text::LayoutJob::default();
                                job.append(name, 0.0, egui::TextFormat::simple(theme::regular(13.5), palette.text));
                                if !folder.is_empty() {
                                    job.append(
                                        folder,
                                        10.0,
                                        egui::TextFormat::simple(theme::regular(12.0), palette.text_tertiary),
                                    );
                                }
                                job.wrap =
                                    egui::text::TextWrapping::truncate_at_width(rect.width() - 44.0 - detail_width);
                                let galley = ui.painter().layout_job(job);
                                ui.painter().with_clip_rect(rect).galley(
                                    pos2(rect.min.x + 32.0, rect.center().y - galley.size().y / 2.0),
                                    galley,
                                    Color32::PLACEHOLDER,
                                );
                                if !item.detail.is_empty() {
                                    ui.painter().text(
                                        pos2(rect.max.x - 10.0, rect.center().y),
                                        Align2::RIGHT_CENTER,
                                        &item.detail,
                                        theme::mono(11.0),
                                        palette.text_tertiary,
                                    );
                                }
                                if row.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    chosen = Some((item.entry.clone(), ui.input(|i| i.modifiers.command), false));
                                }
                            }
                        });
                });
        });
    if modal.should_close() {
        close = true;
    }
    if let Some((entry, new_tab, _)) = chosen {
        let mode = state.mode.clone();
        apply(app, ctx, entry, new_tab, &mode);
        return;
    }
    if !close {
        app.palette = Some(state);
    }
}

fn apply(app: &mut App, ctx: &egui::Context, entry: Entry, new_tab: bool, mode: &Mode) {
    match entry {
        Entry::Builtin(id) => commands::run(app, ctx, id),
        Entry::Plugin(plugin, id) => commands::run_plugin(app, plugin, &id),
        Entry::Page(plugin, page) => app.open_plugin_page(plugin, &page),
        Entry::File(path) | Entry::Alias(path) => app.open_path(&path, new_tab),
        Entry::Create(name) => {
            let name = name.trim().trim_end_matches(".md").to_string();
            let existing = app.vault.as_ref().and_then(|v| v.resolve(&name, ""));
            match existing {
                Some(path) => app.open_path(&path, new_tab),
                None => {
                    app.create_note(None, Some(name), true);
                }
            }
        }
        Entry::Template(path) => {
            let Some(vault) = &app.vault else {
                return;
            };
            let template = vault.read_text(&path).unwrap_or_default();
            let title = app
                .active_path()
                .map(|p| sooth_vault::stem_of(&p).to_string())
                .unwrap_or_default();
            let content = vault.apply_template(&template, &title);
            match app.active_note() {
                Some(note) => note.pending_insert.push(content),
                None => app.notify("Abra uma nota para inserir o modelo."),
            }
        }
        Entry::Folder(folder) => {
            if let Mode::Move(source) = mode {
                let to = sooth_vault::join(&folder, sooth_vault::name_of(source));
                app.rename(source, &to);
            }
        }
    }
}
