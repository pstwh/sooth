use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::{Duration, Instant};

use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{glass, icons, widgets};
use sooth_audio::RecorderState;
use sooth_vault::config::Bookmark;
use sooth_vault::{FileKind, Vault};

use crate::app::{App, LeftPanel};
use crate::commands;
use crate::i18n::{t, tf, tn};
use crate::services::recording::Origin;
use crate::services::sync::Operation;
use crate::views::dialogs::Dialog;
use crate::views::palette::PaletteState;
use crate::workspace::TabKind;

#[derive(Default)]
pub struct ExplorerState {
    pub expanded: BTreeSet<String>,
    pub selected: Option<String>,
    pub scroll_to: Option<String>,
}

impl ExplorerState {
    pub fn reveal(&mut self, path: &str) {
        let mut folder = sooth_vault::parent_of(path).to_string();
        while !folder.is_empty() {
            self.expanded.insert(folder.clone());
            folder = sooth_vault::parent_of(&folder).to_string();
        }
        self.selected = Some(path.to_string());
        self.scroll_to = Some(path.to_string());
    }

    pub fn selected_folder(&self, vault: Option<&Vault>) -> Option<String> {
        let selected = self.selected.as_ref()?;
        let vault = vault?;
        if vault.is_folder(selected) {
            Some(selected.clone())
        } else {
            Some(sooth_vault::parent_of(selected).to_string())
        }
    }
}

#[derive(Default)]
pub struct SearchState {
    pub query: String,
    pub focus: bool,
    pub dirty: bool,
    pub results: Vec<sooth_vault::search::SearchHit>,
    pub searched: String,
    pub generation: u64,
    pub changed_at: Option<Instant>,
    pub collapsed: HashSet<String>,
}

pub fn left(app: &mut App, ui: &mut Ui) {
    egui::Panel::left("left-sidebar")
        .resizable(true)
        .default_size(app.settings.left_width)
        .size_range(220.0..=520.0)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: 2,
            right: 8,
            top: 0,
            bottom: 0,
        }))
        .show(ui, |ui| {
            ui.add_space(6.0);
            if search_pill(ui, t("sidebar.search_notes"), "Ctrl O") {
                let ctx = ui.ctx().clone();
                commands::run(app, &ctx, "switcher");
            }
            ui.add_space(6.0);
            panel_tabs(app, ui);
            ui.add_space(6.0);
            egui::Panel::bottom("left-bottom")
                .resizable(false)
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(Margin {
                    left: 0,
                    right: 0,
                    top: 8,
                    bottom: 12,
                }))
                .show(ui, |ui| {
                    recording_panel(app, ui);
                    ui.add_space(6.0);
                    sync_line(app, ui);
                });
            egui::CentralPanel::no_frame().show(ui, |ui| match app.left {
                LeftPanel::Files => explorer(app, ui),
                LeftPanel::Search => search(app, ui),
                LeftPanel::Bookmarks => bookmarks(app, ui),
                LeftPanel::Tags => tags(app, ui),
                LeftPanel::Git => crate::views::git::panel(app, ui),
            });
        });
}

fn search_pill(ui: &mut Ui, label: &str, keys: &str) -> bool {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    ui.painter().rect_filled(rect, 8, palette.surface);
    ui.painter().rect_stroke(
        rect,
        8,
        Stroke::new(
            1.0,
            if response.hovered() {
                palette.text_tertiary
            } else {
                palette.rim
            },
        ),
        egui::StrokeKind::Inside,
    );
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::MAGNIFYING_GLASS,
        theme::regular(13.5),
        palette.text_secondary,
    );
    ui.painter().text(
        pos2(rect.min.x + 30.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(13.0),
        palette.text_secondary,
    );
    let galley = ui
        .painter()
        .layout_no_wrap(keys.to_string(), theme::medium(11.5), palette.text_secondary);
    let chip = egui::Rect::from_center_size(
        pos2(rect.max.x - 14.0 - galley.size().x / 2.0 - 6.0, rect.center().y),
        galley.size() + vec2(14.0, 8.0),
    );
    ui.painter().rect_filled(chip, 8, palette.well);
    ui.painter()
        .galley(chip.center() - galley.size() / 2.0, galley, palette.text_secondary);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn panel_tabs(app: &mut App, ui: &mut Ui) {
    let tabs = [
        (LeftPanel::Files, icons::FOLDER, t("sidebar.files")),
        (LeftPanel::Search, icons::MAGNIFYING_GLASS, t("sidebar.search")),
        (LeftPanel::Bookmarks, icons::BOOKMARK_SIMPLE, t("sidebar.bookmarks")),
        (LeftPanel::Tags, icons::HASH, t("sidebar.tags")),
        (LeftPanel::Git, icons::GIT_BRANCH, t("sidebar.git")),
    ];
    let git_dirty = app.sync_ui.status.as_ref().is_some_and(|s| !s.changes.is_empty());
    let specs: Vec<(&str, &str, bool)> = tabs
        .iter()
        .map(|(panel, icon, label)| (*icon, *label, *panel == LeftPanel::Git && git_dirty))
        .collect();
    let selected = tabs.iter().position(|(panel, _, _)| *panel == app.left).unwrap_or(0);
    if let Some(index) = widgets::icon_tabs(ui, "left-tabs", &specs, selected) {
        let panel = tabs[index].0;
        app.left = panel;
        if panel == LeftPanel::Search {
            app.search.focus = true;
        }
        if panel == LeftPanel::Git {
            app.refresh_git_status();
        }
    }
}

fn section_header(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(22.0);
        ui.add_space(6.0);
        ui.label(
            RichText::new(title)
                .font(theme::medium(13.5))
                .color(palette.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), add);
    });
}

fn file_icon(path: &str, is_folder: bool, open: bool) -> &'static str {
    if is_folder {
        return if open { icons::FOLDER_OPEN } else { icons::FOLDER_SIMPLE };
    }
    match FileKind::of(path) {
        FileKind::Canvas => icons::SQUARES_FOUR,
        FileKind::Note => icons::FILE_TEXT,
        FileKind::Image => icons::FILE_IMAGE,
        FileKind::Audio => icons::FILE_AUDIO,
        FileKind::Pdf => icons::FILE_PDF,
        FileKind::Video => icons::MONITOR,
        _ => icons::FILE,
    }
}

struct Tree {
    folders: BTreeMap<String, Vec<String>>,
    files: BTreeMap<String, Vec<String>>,
}

fn build_tree(vault: &Vault, sort: &str) -> Tree {
    let mut folders: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut files: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for folder in &vault.folders {
        folders
            .entry(sooth_vault::parent_of(folder).to_string())
            .or_default()
            .push(folder.clone());
    }
    for path in vault.files.keys() {
        files
            .entry(sooth_vault::parent_of(path).to_string())
            .or_default()
            .push(path.clone());
    }
    for list in folders.values_mut() {
        list.sort_by_key(|p| sooth_vault::name_of(p).to_lowercase());
    }
    for list in files.values_mut() {
        match sort {
            "name-desc" => list.sort_by_key(|p| std::cmp::Reverse(sooth_vault::name_of(p).to_lowercase())),
            "modified" => list.sort_by_key(|p| std::cmp::Reverse(vault.files.get(p).and_then(|f| f.modified))),
            "created" => list.sort_by_key(|p| std::cmp::Reverse(vault.files.get(p).and_then(|f| f.created))),
            _ => list.sort_by_key(|p| sooth_vault::name_of(p).to_lowercase()),
        }
    }
    Tree { folders, files }
}

enum TreeAction {
    Open(String, bool),
    Toggle(String),
    Move { from: String, to_folder: String },
    Dialog(Dialog),
    NewNote(String),
    Bookmark(String),
    History(String),
    Plugin(usize, String, String),
    Reveal(String),
    Mention(String, bool),
    ExportPdf(String),
    OpenMarkdown(String),
    Palette(PaletteState),
}

fn explorer(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let mut actions: Vec<TreeAction> = Vec::new();
    let ctx = ui.ctx().clone();
    section_header(ui, t("sidebar.files"), |ui| {
        if app.rescanning {
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            egui::Spinner::new()
                .size(12.0)
                .color(palette.text_tertiary)
                .paint_at(ui, egui::Rect::from_center_size(rect.center(), vec2(12.0, 12.0)));
        } else if widgets::icon_button_ex(ui, icons::ARROW_CLOCKWISE, t("sidebar.refresh_files"), 22.0, None).clicked()
        {
            app.refresh_vault();
        }
        if widgets::icon_button_ex(ui, icons::ARROWS_DOWN_UP, t("sidebar.sort"), 22.0, None).clicked() {
            app.settings.sort_mode = match app.settings.sort_mode.as_str() {
                "name" => "name-desc",
                "name-desc" => "modified",
                "modified" => "created",
                _ => "name",
            }
            .into();
            let label = match app.settings.sort_mode.as_str() {
                "name-desc" => t("sidebar.sort_name_desc"),
                "modified" => t("sidebar.sort_modified"),
                "created" => t("sidebar.sort_created"),
                _ => t("sidebar.sort_name"),
            };
            app.notify(label);
            app.save_settings();
        }
        if widgets::icon_button_ex(ui, icons::CARET_DOUBLE_LEFT, t("sidebar.collapse_all"), 22.0, None).clicked() {
            app.explorer.expanded.clear();
        }
        if widgets::icon_button_ex(ui, icons::FOLDER_PLUS, t("sidebar.new_folder"), 22.0, None).clicked() {
            commands::run(app, &ctx, "new-folder");
        }
        if widgets::icon_button_ex(ui, icons::NOTE_PENCIL, t("sidebar.new_note_shortcut"), 22.0, None).clicked() {
            let folder = app.explorer.selected_folder(app.vault.as_ref());
            actions.push(TreeAction::NewNote(folder.unwrap_or_default()));
        }
    });
    let Some(vault) = &app.vault else {
        return;
    };
    let tree = build_tree(vault, &app.settings.sort_mode);
    let active = app.active_path();
    let new_menu: Vec<(usize, sooth_api::Command)> = app
        .plugins
        .all_commands()
        .into_iter()
        .filter(|(_, c)| c.in_new_menu)
        .collect();
    let scroll_to = app.explorer.scroll_to.take();
    let output = ScrollArea::vertical()
        .id_salt("explorer")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut ctx = RowCx {
                tree: &tree,
                vault,
                expanded: &app.explorer.expanded,
                selected: app.explorer.selected.as_deref(),
                active: active.as_deref(),
                actions: &mut actions,
                new_menu: &new_menu,
                scroll_to: scroll_to.as_deref(),
                bookmarked: &app.bookmarks,
                plugins: &app.plugins,
            };
            folder_children(ui, "", 0, &mut ctx);
            let (rest, response) = ui.allocate_exact_size(
                vec2(ui.available_width(), ui.available_height().max(60.0)),
                Sense::click(),
            );
            if let Some(payload) = response.dnd_release_payload::<String>() {
                actions.push(TreeAction::Move {
                    from: (*payload).clone(),
                    to_folder: String::new(),
                });
            }
            if response.dnd_hover_payload::<String>().is_some() {
                ui.painter()
                    .rect_stroke(rest, 6, Stroke::new(1.0, palette.accent), egui::StrokeKind::Inside);
            }
            egui::Popup::context_menu(&response).show(|ui| {
                if widgets::menu_item(ui, icons::NOTE_PENCIL, t("sidebar.new_note"), false) {
                    actions.push(TreeAction::NewNote(String::new()));
                }
                if widgets::menu_item(ui, icons::FOLDER_PLUS, t("sidebar.new_folder"), false) {
                    actions.push(TreeAction::Dialog(Dialog::NewFolder {
                        parent: Some(String::new()),
                        name: t("sidebar.new_folder_default_name").into(),
                    }));
                }
                for (plugin, command) in &new_menu {
                    if widgets::menu_item(ui, &command.icon, &command.name, false) {
                        actions.push(TreeAction::Plugin(*plugin, command.id.clone(), String::new()));
                    }
                }
            });
        });
    let _ = output;
    for action in actions {
        match action {
            TreeAction::Open(path, new_tab) => {
                app.explorer.selected = Some(path.clone());
                app.open_path(&path, new_tab);
            }
            TreeAction::Toggle(folder) => {
                if !app.explorer.expanded.remove(&folder) {
                    app.explorer.expanded.insert(folder.clone());
                }
                app.explorer.selected = Some(folder);
            }
            TreeAction::Move { from, to_folder } => {
                if from == to_folder
                    || to_folder.starts_with(&format!("{from}/"))
                    || sooth_vault::parent_of(&from) == to_folder
                {
                    continue;
                }
                let to = sooth_vault::join(&to_folder, sooth_vault::name_of(&from));
                app.rename(&from, &to);
                if !to_folder.is_empty() {
                    app.explorer.expanded.insert(to_folder);
                }
            }
            TreeAction::Dialog(dialog) => app.dialog = Some(dialog),
            TreeAction::NewNote(folder) => {
                app.create_note(Some(folder), None, true);
            }
            TreeAction::Bookmark(path) => app.toggle_bookmark(&path),
            TreeAction::History(path) => app.open_history(&path),
            TreeAction::Plugin(plugin, id, folder) => {
                app.explorer.selected = Some(folder);
                commands::run_plugin(app, plugin, &id);
            }
            TreeAction::ExportPdf(path) => crate::views::export::open(app, &path),
            TreeAction::Mention(path, folder) => {
                let reference =
                    crate::views::assistant::mention(&if folder { format!("{path}/") } else { path.clone() });
                app.home = Some(crate::app::Home::Assistant);
                app.assistant.focus_next = true;
                match app.assistant.session.as_ref() {
                    Some(session) if app.assistant.pending_paste.is_none() => session.paste(&reference),
                    _ => app.assistant.pending_paste = Some(reference),
                }
            }
            TreeAction::Reveal(path) => {
                if let Some(vault) = &app.vault {
                    let abs = vault.abs(&path);
                    let target = if abs.is_dir() {
                        abs
                    } else {
                        abs.parent().map(|p| p.to_path_buf()).unwrap_or(abs)
                    };
                    crate::media::open_external(&target);
                }
            }
            TreeAction::OpenMarkdown(path) => app.open_markdown_view(&path),
            TreeAction::Palette(state) => app.palette = Some(state),
        }
    }
}

struct RowCx<'a> {
    tree: &'a Tree,
    vault: &'a Vault,
    expanded: &'a BTreeSet<String>,
    selected: Option<&'a str>,
    active: Option<&'a str>,
    actions: &'a mut Vec<TreeAction>,
    new_menu: &'a [(usize, sooth_api::Command)],
    scroll_to: Option<&'a str>,
    bookmarked: &'a [serde_json::Value],
    plugins: &'a crate::plugins::PluginManager,
}

fn folder_children(ui: &mut Ui, folder: &str, depth: usize, cx: &mut RowCx<'_>) {
    if let Some(children) = cx.tree.folders.get(folder) {
        for child in children {
            let open = cx.expanded.contains(child);
            row(ui, child, depth, true, open, cx);
            if open {
                folder_children(ui, child, depth + 1, cx);
            }
        }
    }
    if let Some(files) = cx.tree.files.get(folder) {
        for file in files {
            row(ui, file, depth, false, false, cx);
        }
    }
}

fn row(ui: &mut Ui, path: &str, depth: usize, is_folder: bool, open: bool, cx: &mut RowCx<'_>) {
    let palette = Palette::of(ui.ctx());
    let height = 24.0;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
    if cx.scroll_to == Some(path) {
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
    let is_active = cx.active == Some(path);
    let is_selected = cx.selected == Some(path);
    let hover_drop = is_folder && response.dnd_hover_payload::<String>().is_some();
    if is_active {
        glass::panel(ui.painter(), rect, 7, palette.selected(), &palette, true);
    } else if hover_drop {
        ui.painter().rect_filled(rect, 7, palette.accent_soft);
        ui.painter()
            .rect_stroke(rect, 7, Stroke::new(1.0, palette.accent), egui::StrokeKind::Inside);
    } else if is_selected || response.hovered() {
        ui.painter().rect_filled(rect, 7, palette.fill);
    }
    let indent = 8.0 + depth as f32 * 14.0;
    for level in 0..depth {
        let x = rect.min.x + 14.0 + level as f32 * 14.0;
        ui.painter().vline(
            x,
            rect.y_range(),
            Stroke::new(1.0, palette.separator.gamma_multiply(0.7)),
        );
    }
    let mut x = rect.min.x + indent;
    if is_folder {
        ui.painter().text(
            pos2(x + 5.0, rect.center().y),
            Align2::CENTER_CENTER,
            if open { icons::CARET_DOWN } else { icons::CARET_RIGHT },
            theme::regular(10.5),
            palette.text_tertiary,
        );
    }
    x += 14.0;
    let plugin_icon = (!is_folder).then(|| cx.plugins.handler_icon(cx.vault, path)).flatten();
    ui.painter().text(
        pos2(x + 6.0, rect.center().y),
        Align2::CENTER_CENTER,
        plugin_icon.unwrap_or_else(|| file_icon(path, is_folder, open).to_string()),
        theme::regular(14.0),
        if is_active {
            palette.accent
        } else if is_folder {
            palette.text_secondary
        } else {
            palette.text_tertiary
        },
    );
    x += 18.0;
    let name = sooth_vault::name_of(path);
    let (stem, ext) = if is_folder {
        (name.to_string(), String::new())
    } else if let Some(stem) = name.strip_suffix(".md") {
        (stem.to_string(), String::new())
    } else {
        match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), e.to_uppercase()),
            None => (name.to_string(), String::new()),
        }
    };
    let chip = (!ext.is_empty()).then(|| {
        ui.painter()
            .layout_no_wrap(ext.to_lowercase(), theme::mono_medium(9.5), palette.text_tertiary)
    });
    let chip_width = chip.as_ref().map(|c| c.size().x + 14.0).unwrap_or(0.0);
    let available = rect.max.x - x - 8.0 - chip_width;
    let galley = ui.painter().layout_no_wrap(
        stem,
        if is_active {
            theme::medium(13.0)
        } else {
            theme::regular(13.0)
        },
        if is_active || is_folder {
            palette.text
        } else {
            palette.text.gamma_multiply(0.82)
        },
    );
    let width = available.max(20.0);
    let overflow = galley.size().x > width;
    let clip_width = if overflow { width - 12.0 } else { width };
    let clip = egui::Rect::from_min_max(pos2(x, rect.min.y), pos2(x + clip_width, rect.max.y));
    ui.painter().with_clip_rect(clip).galley(
        pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        Color32::PLACEHOLDER,
    );
    if overflow {
        ui.painter().text(
            pos2(clip.max.x, rect.center().y),
            Align2::LEFT_CENTER,
            "…",
            theme::regular(13.0),
            palette.text_tertiary,
        );
    }
    if let Some(chip) = chip {
        let chip_rect = egui::Rect::from_min_size(
            pos2(rect.max.x - chip.size().x - 12.0, rect.center().y - 8.0),
            vec2(chip.size().x + 8.0, 16.0),
        );
        ui.painter().rect_filled(chip_rect, 4, palette.fill);
        ui.painter().galley(
            chip_rect.min + vec2(4.0, 8.0 - chip.size().y / 2.0),
            chip,
            palette.text_tertiary,
        );
    }
    if !is_folder {
        response.dnd_set_drag_payload(path.to_string());
    } else {
        response.dnd_set_drag_payload(path.to_string());
        if let Some(payload) = response.dnd_release_payload::<String>() {
            cx.actions.push(TreeAction::Move {
                from: (*payload).clone(),
                to_folder: path.to_string(),
            });
        }
    }
    if response.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if let Some(pointer) = ui.ctx().pointer_interact_pos() {
            let painter = ui
                .ctx()
                .layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag-ghost")));
            let label = sooth_vault::name_of(path);
            let galley = painter.layout_no_wrap(label.to_string(), theme::medium(12.5), palette.text);
            let ghost = egui::Rect::from_min_size(pointer + vec2(12.0, 6.0), galley.size() + vec2(16.0, 8.0));
            painter.rect_filled(ghost, 6, palette.surface);
            painter.rect_stroke(ghost, 6, Stroke::new(1.0, palette.separator), egui::StrokeKind::Inside);
            painter.galley(ghost.min + vec2(8.0, 4.0), galley, palette.text);
        }
    }
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() || response.middle_clicked() {
        if is_folder {
            cx.actions.push(TreeAction::Toggle(path.to_string()));
        } else {
            let new_tab = response.middle_clicked() || ui.input(|i| i.modifiers.command);
            cx.actions.push(TreeAction::Open(path.to_string(), new_tab));
        }
    }
    let bookmarked = cx
        .bookmarked
        .iter()
        .any(|b| b.get("path").and_then(|p| p.as_str()) == Some(path));
    egui::Popup::context_menu(&response).show(|ui| {
        if widgets::menu_item(ui, icons::SPARKLE, t("sidebar.ask_assistant"), false) {
            cx.actions.push(TreeAction::Mention(path.to_string(), is_folder));
        }
        ui.separator();
        if is_folder {
            if widgets::menu_item(ui, icons::NOTE_PENCIL, t("sidebar.new_note"), false) {
                cx.actions.push(TreeAction::NewNote(path.to_string()));
            }
            if widgets::menu_item(ui, icons::FOLDER_PLUS, t("sidebar.new_folder"), false) {
                cx.actions.push(TreeAction::Dialog(Dialog::NewFolder {
                    parent: Some(path.to_string()),
                    name: t("sidebar.new_folder_default_name").into(),
                }));
            }
            for (plugin, command) in cx.new_menu {
                if widgets::menu_item(ui, &command.icon, &command.name, false) {
                    cx.actions
                        .push(TreeAction::Plugin(*plugin, command.id.clone(), path.to_string()));
                }
            }
            ui.separator();
        } else {
            if widgets::menu_item(ui, icons::ARROW_SQUARE_OUT, t("sidebar.open_new_tab"), false) {
                cx.actions.push(TreeAction::Open(path.to_string(), true));
            }
            if path.ends_with(".md")
                && cx.vault.notes.get(path).is_some_and(|n| n.meta.frontmatter.is_some())
                && path.contains(".excalidraw")
                && widgets::menu_item(ui, icons::FILE_TEXT, t("sidebar.open_as_markdown"), false)
            {
                cx.actions.push(TreeAction::OpenMarkdown(path.to_string()));
            }
            if widgets::menu_item(
                ui,
                icons::BOOKMARK_SIMPLE,
                if bookmarked {
                    t("sidebar.remove_bookmark")
                } else {
                    t("sidebar.bookmark")
                },
                false,
            ) {
                cx.actions.push(TreeAction::Bookmark(path.to_string()));
            }
            if widgets::menu_item(ui, icons::CLOCK, t("sidebar.version_history"), false) {
                cx.actions.push(TreeAction::History(path.to_string()));
            }
        }
        if widgets::menu_item(ui, icons::PENCIL_SIMPLE, t("sidebar.rename"), false) {
            let name = sooth_vault::name_of(path).to_string();
            let name = if is_folder {
                name
            } else {
                name.strip_suffix(".md").map(str::to_string).unwrap_or(name)
            };
            cx.actions.push(TreeAction::Dialog(Dialog::Rename {
                path: path.to_string(),
                name,
            }));
        }
        if widgets::menu_item(ui, icons::FOLDER_OPEN, t("sidebar.move_to"), false) {
            cx.actions
                .push(TreeAction::Palette(PaletteState::move_file(path.to_string())));
        }
        if !is_folder
            && path.ends_with(".md")
            && !path.ends_with(".excalidraw.md")
            && widgets::menu_item(ui, icons::FILE_PDF, t("sidebar.export_pdf"), false)
        {
            cx.actions.push(TreeAction::ExportPdf(path.to_string()));
        }
        if widgets::menu_item(ui, icons::COPY, t("sidebar.copy_path"), false) {
            ui.ctx().copy_text(path.to_string());
        }
        if widgets::menu_item(ui, icons::ARROW_UP_RIGHT, t("sidebar.reveal"), false) {
            cx.actions.push(TreeAction::Reveal(path.to_string()));
        }
        ui.separator();
        if widgets::menu_item(ui, icons::TRASH, t("sidebar.delete"), true) {
            cx.actions
                .push(TreeAction::Dialog(Dialog::ConfirmDelete(path.to_string())));
        }
    });
}

fn highlight_job(text: &str, ranges: &[(usize, usize)], palette: &Palette) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let base = egui::TextFormat {
        font_id: theme::regular(12.0),
        color: palette.text_secondary,
        ..Default::default()
    };
    let mut hit = base.clone();
    hit.color = palette.text;
    hit.background = theme::tint(palette.orange, 90);
    let trimmed_start = text.len() - text.trim_start().len();
    let first = ranges.first().map(|r| r.0).unwrap_or(0);
    let window_start = if first > 60 {
        let mut start = first - 50;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        start
    } else {
        trimmed_start.min(first)
    };
    let mut last = window_start;
    if window_start > trimmed_start {
        job.append("…", 0.0, base.clone());
    }
    for (start, end) in ranges {
        if *start < last || *end > text.len() || !text.is_char_boundary(*start) || !text.is_char_boundary(*end) {
            continue;
        }
        job.append(&text[last..*start], 0.0, base.clone());
        job.append(&text[*start..*end], 0.0, hit.clone());
        last = *end;
    }
    let tail_end = (last + 200).min(text.len());
    let mut tail_end = tail_end;
    while !text.is_char_boundary(tail_end) {
        tail_end -= 1;
    }
    job.append(&text[last..tail_end], 0.0, base);
    job
}

fn search(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    section_header(ui, t("sidebar.search"), |_| {});
    let response = widgets::search_field(
        ui,
        "global-search",
        &mut app.search.query,
        t("sidebar.search_hint"),
        ui.available_width(),
    );
    if app.search.focus {
        response.request_focus();
        app.search.focus = false;
    }
    if response.changed() {
        app.search.changed_at = Some(Instant::now());
    }
    let generation = app.vault.as_ref().map(|v| v.generation).unwrap_or(0);
    let due = app
        .search
        .changed_at
        .is_some_and(|t| t.elapsed() > Duration::from_millis(160))
        || app.search.dirty
        || (generation != app.search.generation && !app.search.query.is_empty());
    if due && let Some(vault) = &app.vault {
        app.search.results = vault.search(&app.search.query, 200);
        app.search.searched = app.search.query.clone();
        app.search.generation = generation;
        app.search.changed_at = None;
        app.search.dirty = false;
    } else if app.search.changed_at.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(170));
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let total: usize = app.search.results.iter().map(|h| h.total.max(1)).sum();
        if !app.search.searched.is_empty() {
            ui.label(
                RichText::new(tf(
                    "sidebar.search_stats",
                    &[("notes", &app.search.results.len()), ("results", &total)],
                ))
                .font(theme::regular(11.5))
                .color(palette.text_tertiary),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !app.search.query.is_empty()
                && widgets::icon_button_ex(ui, icons::BOOKMARK_SIMPLE, t("sidebar.bookmark_search"), 20.0, None)
                    .clicked()
                && let Some(vault) = &app.vault
            {
                let bookmark = Bookmark::Search {
                    query: app.search.query.clone(),
                    title: None,
                    ctime: None,
                };
                app.bookmarks.push(bookmark.to_value());
                let _ = sooth_vault::config::save_bookmarks(&vault.root, &app.bookmarks);
            }
        });
    });
    let mut open: Option<(String, Option<usize>, bool)> = None;
    ScrollArea::vertical()
        .id_salt("search-results")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if app.search.searched.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(t("sidebar.search_help"))
                        .font(theme::regular(11.5))
                        .color(palette.text_tertiary),
                );
            }
            for hit in &app.search.results {
                let collapsed = app.search.collapsed.contains(&hit.path);
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect, 6, palette.fill);
                }
                ui.painter().text(
                    pos2(rect.min.x + 8.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    if collapsed {
                        icons::CARET_RIGHT
                    } else {
                        icons::CARET_DOWN
                    },
                    theme::regular(10.0),
                    palette.text_tertiary,
                );
                ui.painter().text(
                    pos2(rect.min.x + 18.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    sooth_vault::stem_of(&hit.path),
                    theme::medium(12.5),
                    palette.text,
                );
                ui.painter().text(
                    pos2(rect.max.x - 6.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    hit.total.to_string(),
                    theme::mono(10.5),
                    palette.text_tertiary,
                );
                let response = response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(&hit.path);
                if response.clicked() {
                    if ui
                        .input(|i| i.pointer.interact_pos())
                        .is_some_and(|p| p.x < rect.min.x + 16.0)
                    {
                        if !app.search.collapsed.remove(&hit.path) {
                            app.search.collapsed.insert(hit.path.clone());
                        }
                    } else {
                        open = Some((hit.path.clone(), None, ui.input(|i| i.modifiers.command)));
                    }
                }
                if collapsed {
                    continue;
                }
                for line in &hit.lines {
                    let job = highlight_job(&line.text, &line.ranges, &palette);
                    let response = Frame::new()
                        .inner_margin(Margin {
                            left: 18,
                            right: 6,
                            top: 3,
                            bottom: 3,
                        })
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.add(egui::Label::new(job).wrap());
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand);
                    if response.hovered() {
                        ui.painter().rect_filled(response.rect, 6, palette.fill);
                    }
                    if response.clicked() {
                        open = Some((hit.path.clone(), Some(line.line), ui.input(|i| i.modifiers.command)));
                    }
                }
                ui.add_space(4.0);
            }
        });
    if let Some((path, line, new_tab)) = open {
        app.open_path(&path, new_tab);
        if let Some(line) = line
            && let Some(TabKind::Note(note)) = app.tabs.get_mut(app.active).map(|t| &mut t.kind)
        {
            note.scroll_to_line = Some(line);
            if !app.search.query.is_empty() {
                note.find.query = app
                    .search
                    .query
                    .split_whitespace()
                    .find(|t| !t.contains(':') && !t.starts_with('-') && !t.starts_with('#'))
                    .unwrap_or("")
                    .trim_matches('"')
                    .to_string();
            }
        }
    }
}

fn bookmarks(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    section_header(ui, t("sidebar.bookmarks"), |ui| {
        if let Some(path) = app.active_path()
            && widgets::icon_button_ex(ui, icons::PLUS, t("sidebar.bookmark_current"), 22.0, None).clicked()
        {
            app.toggle_bookmark(&path);
        }
    });
    let mut action: Option<(Bookmark, bool)> = None;
    let mut remove: Option<usize> = None;
    ScrollArea::vertical()
        .id_salt("bookmarks")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if app.bookmarks.is_empty() {
                widgets::empty_state(
                    ui,
                    icons::BOOKMARK_SIMPLE,
                    t("sidebar.no_bookmarks"),
                    t("sidebar.no_bookmarks_hint"),
                );
            }
            for (index, value) in app.bookmarks.iter().enumerate() {
                let bookmark = Bookmark::from_value(value);
                bookmark_row(ui, &bookmark, 0, &palette, &mut action, &mut || remove = Some(index));
            }
        });
    if let Some(index) = remove {
        app.bookmarks.remove(index);
        if let Some(vault) = &app.vault {
            let _ = sooth_vault::config::save_bookmarks(&vault.root, &app.bookmarks);
        }
    }
    if let Some((bookmark, new_tab)) = action {
        match bookmark {
            Bookmark::File { path, subpath, .. } => {
                if let Some(sub) = subpath.filter(|s| !s.is_empty()) {
                    app.follow_link(&format!("{path}{sub}"), "", new_tab);
                } else {
                    app.open_path(&path, new_tab);
                }
            }
            Bookmark::Heading { path, subpath, .. } | Bookmark::Block { path, subpath, .. } => {
                app.follow_link(&format!("{path}{subpath}"), "", new_tab)
            }
            Bookmark::Folder { path, .. } => {
                app.explorer.reveal(&format!("{path}/x"));
                app.explorer.expanded.insert(path.clone());
                app.explorer.selected = Some(path);
                app.left = LeftPanel::Files;
            }
            Bookmark::Search { query, .. } => {
                app.search.query = query;
                app.search.dirty = true;
                app.left = LeftPanel::Search;
            }
            _ => {}
        }
    }
}

fn bookmark_row(
    ui: &mut Ui,
    bookmark: &Bookmark,
    depth: usize,
    palette: &Palette,
    action: &mut Option<(Bookmark, bool)>,
    remove: &mut dyn FnMut(),
) {
    let icon = match bookmark {
        Bookmark::File { .. } => icons::FILE_TEXT,
        Bookmark::Folder { .. } => icons::FOLDER_SIMPLE,
        Bookmark::Search { .. } => icons::MAGNIFYING_GLASS,
        Bookmark::Heading { .. } => icons::TEXT_H,
        Bookmark::Block { .. } => icons::QUOTES,
        Bookmark::Group { .. } => icons::BOOKMARKS_SIMPLE,
        Bookmark::Unknown => icons::GRAPH,
    };
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 7, palette.fill);
    }
    let x = rect.min.x + 10.0 + depth as f32 * 14.0;
    ui.painter().text(
        pos2(x + 6.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(13.5),
        palette.text_secondary,
    );
    let title = bookmark.title();
    ui.painter().text(
        pos2(x + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        if title.is_empty() {
            t("sidebar.graph_bookmark").to_string()
        } else {
            title
        },
        theme::regular(13.0),
        palette.text,
    );
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    if response.clicked() || response.middle_clicked() {
        *action = Some((
            bookmark.clone(),
            response.middle_clicked() || ui.input(|i| i.modifiers.command),
        ));
    }
    egui::Popup::context_menu(&response).show(|ui| {
        if depth == 0 && widgets::menu_item(ui, icons::TRASH, t("sidebar.remove_bookmark"), true) {
            remove();
        }
    });
    if let Bookmark::Group { items, .. } = bookmark {
        for item in items {
            bookmark_row(ui, item, depth + 1, palette, action, &mut || {});
        }
    }
}

fn tags(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    section_header(ui, t("sidebar.tags"), |_| {});
    let Some(vault) = &app.vault else {
        return;
    };
    let counts = vault.tags();
    let mut clicked = None;
    ScrollArea::vertical()
        .id_salt("tags")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if counts.is_empty() {
                widgets::empty_state(ui, icons::HASH, t("sidebar.no_tags"), t("sidebar.no_tags_hint"));
            }
            let mut sorted: Vec<(&String, &usize)> = counts.iter().collect();
            sorted.sort_by_key(|a| a.0.to_lowercase());
            for (tag, count) in sorted {
                let depth = tag.matches('/').count();
                let name = tag.rsplit('/').next().unwrap_or(tag);
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect, 7, palette.fill);
                }
                let x = rect.min.x + 8.0 + depth as f32 * 14.0;
                widgets::text_truncated(
                    ui.painter(),
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("#{name}"),
                    theme::regular(13.0),
                    palette.tag_color(tag),
                    rect.max.x - x - 36.0,
                );
                ui.painter().text(
                    pos2(rect.max.x - 8.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    count.to_string(),
                    theme::mono(11.0),
                    palette.text_tertiary,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    clicked = Some(tag.clone());
                }
            }
        });
    if let Some(tag) = clicked {
        app.search.query = format!("tag:#{tag}");
        app.search.dirty = true;
        app.left = LeftPanel::Search;
    }
}

fn clock(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds >= 3600 {
        format!("{}:{:02}:{:02}", seconds / 3600, (seconds % 3600) / 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

fn timer_panel(app: &mut App, ui: &mut Ui) {
    let Some(root) = app.vault.as_ref().map(|v| v.root.clone()) else {
        return;
    };
    let id = ui.make_persistent_id("active-timer");
    let cached: Option<(f64, Option<sooth_time::Active>)> = ui.data(|d| d.get_temp(id));
    let now = ui.input(|i| i.time);
    let active = match cached {
        Some((at, active)) if now - at < 3.0 => active,
        _ => {
            let active = sooth_time::active(&root);
            ui.data_mut(|d| d.insert_temp(id, (now, active.clone())));
            active
        }
    };
    let Some(active) = active else {
        return;
    };
    let palette = Palette::of(ui.ctx());
    let elapsed = active.elapsed().num_seconds().max(0);
    let mut stop = false;
    let mut open = false;
    Frame::new()
        .fill(palette.soft(palette.accent))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::containers::Sides::new().shrink_left().truncate().show(
                ui,
                |ui| {
                    let response = ui
                        .add(
                            egui::Label::new(
                                RichText::new(format!("{} {}", icons::TIMER, active.title))
                                    .font(theme::semibold(12.5))
                                    .color(palette.text),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(tf("sidebar.open_board", &[("name", &active.board)]));
                    if response.clicked() {
                        open = true;
                    }
                },
                |ui| {
                    if widgets::icon_button_ex(ui, icons::STOP, t("sidebar.stop_timer"), 22.0, Some(palette.red))
                        .clicked()
                    {
                        stop = true;
                    }
                    ui.label(
                        RichText::new(format!(
                            "{}:{:02}:{:02}",
                            elapsed / 3600,
                            (elapsed % 3600) / 60,
                            elapsed % 60
                        ))
                        .font(theme::mono(12.5))
                        .color(palette.text),
                    );
                },
            );
        });
    ui.add_space(6.0);
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    if stop {
        if let Err(err) = sooth_time::stop(&root) {
            app.error(tf("sidebar.stop_timer_failed", &[("error", &err)]));
        }
        ui.data_mut(|d| d.remove::<(f64, Option<sooth_time::Active>)>(id));
    }
    if open {
        app.open_path(&active.board, false);
    }
}

fn recording_panel(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let snapshot = app.recording.snapshot();
    let status = app.transcription.status();
    if let Some(current) = &status.current {
        Frame::new()
            .fill(palette.fill)
            .corner_radius(10)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(12.0));
                    let text = if status.local_starting {
                        t("sidebar.starting_local_model").to_string()
                    } else if let Some(id) = sooth_recordings::id_from_url(current) {
                        let when = app
                            .media
                            .session(&id)
                            .and_then(|s| s.started())
                            .map(|d| d.format(t("sidebar.recording_date_format")).to_string())
                            .unwrap_or(id);
                        tf("sidebar.transcribing_recording", &[("when", &when)])
                    } else {
                        tf("sidebar.transcribing_file", &[("name", &sooth_vault::name_of(current))])
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(text)
                                .font(theme::regular(11.5))
                                .color(palette.text_secondary),
                        )
                        .truncate(),
                    );
                });
            });
        ui.add_space(6.0);
    }
    timer_panel(app, ui);
    if snapshot.state == RecorderState::Idle {
        return;
    }
    let paused = snapshot.state == RecorderState::Paused;
    let target = snapshot
        .target_note
        .as_deref()
        .map(|p| sooth_vault::stem_of(p).to_string())
        .unwrap_or_else(|| t("sidebar.new_meeting_note").to_string());
    let mut action = None;
    Frame::new()
        .fill(palette.red_soft)
        .corner_radius(18)
        .corner_radius(12)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if paused {
                    widgets::dot(ui, palette.red, 4.0);
                } else {
                    widgets::pulsing_dot(ui, palette.red, 4.0);
                }
                let label = match (paused, snapshot.origin) {
                    (true, _) => t("sidebar.recording_paused"),
                    (false, Some(Origin::Auto)) => t("sidebar.recording_auto"),
                    _ => t("sidebar.recording"),
                };
                ui.label(RichText::new(label).font(theme::semibold(12.5)).color(palette.red));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(clock(snapshot.elapsed.as_secs() as i64))
                            .font(theme::mono(13.0))
                            .color(palette.text),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::MICROPHONE)
                        .font(theme::regular(12.0))
                        .color(palette.text_secondary),
                );
                widgets::level_meter(ui, snapshot.mic_level, palette.red);
                if snapshot.has_system_audio {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(icons::SPEAKER_HIGH)
                            .font(theme::regular(12.0))
                            .color(palette.text_secondary),
                    );
                    widgets::level_meter(ui, snapshot.sys_level, palette.orange);
                }
                if let Some(screen) = snapshot.screen {
                    ui.add_space(6.0);
                    let text = match screen {
                        sooth_screen::Status::Starting => format!("{} …", icons::MONITOR),
                        sooth_screen::Status::Capturing { saved } => format!("{} {saved}", icons::MONITOR),
                        sooth_screen::Status::Stopped => tf("sidebar.screen_stopped", &[("icon", &icons::MONITOR)]),
                    };
                    ui.label(
                        RichText::new(text)
                            .font(theme::regular(11.5))
                            .color(palette.text_secondary),
                    )
                    .on_hover_text(t("sidebar.screens_captured"));
                }
            });
            ui.add(
                egui::Label::new(
                    RichText::new(format!("→ {target}"))
                        .font(theme::regular(11.5))
                        .color(palette.text_secondary),
                )
                .truncate(),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let pause_icon = if paused { icons::PLAY } else { icons::PAUSE };
                if widgets::round_button(
                    ui,
                    pause_icon,
                    30.0,
                    palette.surface,
                    palette.text,
                    if paused {
                        t("sidebar.resume")
                    } else {
                        t("sidebar.pause")
                    },
                )
                .clicked()
                {
                    action = Some(if paused { "resume" } else { "pause" });
                }
                if widgets::round_button(
                    ui,
                    icons::STOP,
                    30.0,
                    palette.red,
                    Color32::WHITE,
                    t("sidebar.stop_and_save"),
                )
                .clicked()
                {
                    action = Some("stop");
                }
                if widgets::round_button(
                    ui,
                    icons::FLAG,
                    30.0,
                    palette.surface,
                    palette.text,
                    t("sidebar.marker"),
                )
                .clicked()
                {
                    action = Some("marker");
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button_ex(
                        ui,
                        icons::TRASH,
                        t("sidebar.discard_recording"),
                        26.0,
                        Some(palette.red),
                    )
                    .clicked()
                    {
                        action = Some("discard");
                    }
                });
            });
        });
    match action {
        Some("resume") => {
            let result = app.recording.resume();
            app.recording_action(result);
        }
        Some("pause") => {
            let result = app.recording.pause();
            app.recording_action(result);
        }
        Some("stop") => {
            let result = app.recording.stop();
            app.recording_action(result);
        }
        Some("marker") => app.add_marker(),
        Some("discard") => {
            let result = app.recording.discard();
            app.recording_action(result);
        }
        _ => {}
    }
}

fn sync_line(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let busy = app.sync.busy();
    let name = app.vault.as_ref().map(Vault::name).unwrap_or_default();
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    let initials = if initials.is_empty() { "T".to_string() } else { initials };
    let detail = if !app.sync_ui.is_repo {
        t("sidebar.no_sync").to_string()
    } else if !app.sync_ui.conflicts.is_empty() {
        tn("sidebar.conflicts", app.sync_ui.conflicts.len() as u64, &[])
    } else {
        let status = app.sync_ui.status.as_ref();
        let branch = status.map(|s| s.branch.clone()).unwrap_or_else(|| "git".into());
        let changes = status.map(|s| s.changes.len()).unwrap_or(0);
        if changes > 0 {
            tn("sidebar.branch_changes", changes as u64, &[("branch", &branch)])
        } else if let Some(at) = app.sync_ui.last_sync {
            tf(
                "sidebar.branch_synced",
                &[("branch", &branch), ("time", &at.format(t("sidebar.time_format")))],
            )
        } else {
            branch
        }
    };
    let mut open_git = false;
    let mut sync = false;
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let (avatar, avatar_response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
        ui.painter().circle_filled(avatar.center(), 14.0, palette.well);
        ui.painter()
            .circle_stroke(avatar.center(), 14.0, Stroke::new(1.0, palette.rim));
        ui.painter().text(
            avatar.center(),
            Align2::CENTER_CENTER,
            &initials,
            theme::medium(10.5),
            palette.text_secondary,
        );
        let color = if app.sync_ui.last_error.is_some() || !app.sync_ui.conflicts.is_empty() {
            Some(palette.orange)
        } else if app.sync_ui.is_repo {
            Some(palette.green)
        } else {
            None
        };
        if let Some(color) = color {
            let center = avatar.right_bottom() - vec2(5.0, 5.0);
            ui.painter().circle_filled(center, 5.0, palette.glass);
            ui.painter().circle_filled(center, 3.5, color);
        }
        let text = ui
            .vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add(egui::Label::new(RichText::new(&name).font(theme::medium(12.5)).color(palette.text)).truncate());
                ui.add(
                    egui::Label::new(
                        RichText::new(&detail)
                            .font(theme::regular(11.5))
                            .color(palette.text_secondary),
                    )
                    .truncate(),
                );
            })
            .response;
        let hover = match &app.sync_ui.last_error {
            Some(err) => err.clone(),
            None => t("sidebar.switch_vault_tooltip").to_string(),
        };
        let footer = text
            .union(avatar_response)
            .interact(Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hover);
        egui::Popup::menu(&footer).show(|ui| {
            let current = app.vault.as_ref().map(|v| v.root.to_string_lossy().to_string());
            for vault in app.settings.vaults.clone().into_iter().take(8) {
                if Some(&vault) == current.as_ref() {
                    continue;
                }
                let name = std::path::Path::new(&vault)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or(vault.clone());
                if widgets::menu_item(ui, icons::ARCHIVE, &name, false) {
                    app.open_vault(vault.into());
                }
            }
            ui.separator();
            if app.sync_ui.is_repo && widgets::menu_item(ui, icons::GIT_BRANCH, t("sidebar.version_control"), false) {
                open_git = true;
            }
            if widgets::menu_item(ui, icons::FOLDER_OPEN, t("sidebar.open_other_vault"), false)
                && let Some(folder) = rfd::FileDialog::new()
                    .set_title(t("sidebar.open_folder_as_vault"))
                    .pick_folder()
            {
                app.open_vault(folder);
            }
            if widgets::menu_item(ui, icons::ARROW_SQUARE_OUT, t("sidebar.open_vault_folder"), false)
                && let Some(vault) = &app.vault
            {
                crate::media::open_external(&vault.root);
            }
            if widgets::menu_item(ui, icons::X, t("sidebar.close_vault"), false) {
                app.close_vault();
            }
        });

        if app.sync_ui.is_repo {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    ui.add(egui::Spinner::new().size(14.0));
                } else if widgets::icon_button_ex(ui, icons::ARROWS_CLOCKWISE, t("sidebar.sync_now"), 28.0, None)
                    .clicked()
                {
                    sync = true;
                }
            });
        }
    });
    if open_git {
        app.left = LeftPanel::Git;
        app.refresh_git_status();
    }
    if sync {
        app.run_sync(Operation::Sync {
            message: None,
            auto: false,
        });
    }
}
