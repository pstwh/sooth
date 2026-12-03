use egui::{Align, Align2, Color32, CursorIcon, Frame, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::FileKind;

use crate::app::{App, Home};
use crate::editor;
use crate::i18n::{t, tf, tn};
use crate::plugins;
use crate::workspace::TabKind;

pub fn page_header(ui: &mut Ui, title: &str, subtitle: &str) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.label(
            RichText::new(title)
                .font(theme::bold(22.0))
                .extra_letter_spacing(-0.5)
                .color(palette.text),
        );
        if !subtitle.is_empty() {
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle)
                        .font(theme::regular(12.5))
                        .color(palette.text_secondary),
                )
                .wrap(),
            );
        }
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let surface = ui.max_rect();
    let bar = egui::Rect::from_min_max(
        surface.min + vec2(6.0, 4.0),
        pos2(surface.max.x - 6.0, surface.min.y + 36.0),
    );
    ui.painter().hline(
        (surface.min.x + 1.0)..=(surface.max.x - 1.0),
        bar.max.y + 3.0,
        Stroke::new(1.0, palette.separator),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| tab_bar(app, ui));
    let status_height = 22.0;
    let content = egui::Rect::from_min_max(
        pos2(surface.min.x + 18.0, bar.max.y + 10.0),
        pos2(surface.max.x - 18.0, surface.max.y - status_height - 2.0),
    );
    let status = egui::Rect::from_min_max(
        pos2(surface.min.x + 14.0, surface.max.y - status_height - 1.0),
        pos2(surface.max.x - 14.0, surface.max.y - 3.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(content), |ui| {
        ui.set_clip_rect(content.expand2(vec2(14.0, 6.0)));
        content_area(app, ui);
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(status), |ui| status_bar(app, ui));
    ui.allocate_rect(ui.max_rect(), Sense::hover());
}

fn tab_bar(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let mut close = None;
    let mut activate = None;
    let mut reorder: Option<(usize, usize)> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        let back_enabled = app.tabs.get(app.active).is_some_and(|t| !t.back.is_empty());
        let forward_enabled = app.tabs.get(app.active).is_some_and(|t| !t.forward.is_empty());
        if widgets::icon_button_ex(
            ui,
            icons::ARROW_LEFT,
            t("center.back"),
            26.0,
            (!back_enabled).then_some(palette.text_tertiary),
        )
        .clicked()
            && back_enabled
        {
            app.navigate(false);
        }
        if widgets::icon_button_ex(
            ui,
            icons::ARROW_RIGHT,
            t("center.forward"),
            26.0,
            (!forward_enabled).then_some(palette.text_tertiary),
        )
        .clicked()
            && forward_enabled
        {
            app.navigate(true);
        }
        ui.add_space(4.0);
        let mut pinned = vec![
            (Home::Assistant, icons::SPARKLE, t("center.assistant")),
            (Home::Connections, icons::PLUGS_CONNECTED, t("center.connections")),
        ];
        if app.settings.briefing && crate::views::briefing::available(app) {
            pinned.push((Home::Today, icons::SUN, t("center.your_day")));
        }
        for (home, icon, label) in pinned {
            if pinned_tab(ui, icon, label, app.home == Some(home)) {
                app.home = Some(home);
            }
        }
        let (line, _) = ui.allocate_exact_size(vec2(9.0, 28.0), Sense::hover());
        ui.painter().vline(
            line.center().x,
            (line.min.y + 7.0)..=(line.max.y - 7.0),
            Stroke::new(1.0, palette.separator),
        );
        let available = ui.available_width() - 70.0;
        let count = app.tabs.len().max(1);
        let width = (available / count as f32 - 4.0).clamp(84.0, 210.0);
        egui::ScrollArea::horizontal()
            .id_salt("tab-strip")
            .max_width(available)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (index, tab) in app.tabs.iter().enumerate() {
                        let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
                        let selected = index == app.active && app.home.is_none();
                        if selected && app.tab_scroll_target != Some(index) {
                            ui.scroll_to_rect(rect, None);
                        }
                        if selected {
                            ui.painter().rect_filled(rect, 8, palette.well);
                        } else if response.hovered() {
                            ui.painter().rect_filled(rect, 8, palette.fill);
                        }
                        ui.painter().text(
                            pos2(rect.min.x + 14.0, rect.center().y),
                            Align2::CENTER_CENTER,
                            tab.icon().to_string(),
                            theme::regular(13.0),
                            if selected {
                                palette.accent
                            } else {
                                palette.text_tertiary
                            },
                        );
                        let text_rect = egui::Rect::from_min_max(
                            pos2(rect.min.x + 26.0, rect.min.y),
                            pos2(rect.max.x - 24.0, rect.max.y),
                        );
                        let galley = ui.painter().layout_no_wrap(
                            tab.title(),
                            if selected {
                                theme::medium(12.5)
                            } else {
                                theme::regular(12.5)
                            },
                            if selected { palette.text } else { palette.text_secondary },
                        );
                        ui.painter().with_clip_rect(text_rect).galley(
                            pos2(text_rect.min.x, rect.center().y - galley.size().y / 2.0),
                            galley,
                            Color32::PLACEHOLDER,
                        );
                        let close_rect =
                            egui::Rect::from_center_size(pos2(rect.max.x - 13.0, rect.center().y), vec2(18.0, 18.0));
                        let close_hover = ui.rect_contains_pointer(close_rect);
                        if tab.dirty() && !close_hover {
                            ui.painter()
                                .circle_filled(close_rect.center(), 3.5, palette.text_secondary);
                        } else if response.hovered() || selected {
                            if close_hover {
                                ui.painter().rect_filled(close_rect, 5, palette.fill_strong);
                            }
                            ui.painter().text(
                                close_rect.center(),
                                Align2::CENTER_CENTER,
                                icons::X,
                                theme::regular(11.0),
                                palette.text_secondary,
                            );
                        }
                        let response = response.on_hover_text(tab.path().unwrap_or_default());
                        if response.clicked() {
                            if close_hover {
                                close = Some(index);
                            } else {
                                activate = Some(index);
                            }
                        }
                        if response.middle_clicked() {
                            close = Some(index);
                        }
                        response.dnd_set_drag_payload(index);
                        if let Some(from) = response.dnd_release_payload::<usize>() {
                            reorder = Some((*from, index));
                        }
                        egui::Popup::context_menu(&response).show(|ui| {
                            if widgets::menu_item(ui, icons::X, t("center.close"), false) {
                                close = Some(index);
                            }
                            if widgets::menu_item(ui, icons::X_CIRCLE, t("center.close_others"), false) {
                                activate = Some(usize::MAX - index);
                            }
                        });
                    }
                });
            });
        if widgets::icon_button(ui, icons::PLUS, t("center.new_note")).clicked() {
            app.create_note(None, None, true);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::icon_button(ui, icons::SIDEBAR_SIMPLE, t("center.right_sidebar")).clicked() {
                app.settings.right_open = !app.settings.right_open;
                app.save_settings();
            }
        });
    });
    app.tab_scroll_target = app.home.is_none().then_some(app.active);
    if let Some(index) = activate {
        if index > usize::MAX / 2 {
            let keep = usize::MAX - index;
            let mut position = app.tabs.len();
            while position > 0 {
                position -= 1;
                if position != keep && !app.tabs[position].dirty() {
                    app.close_tab(position);
                }
            }
            app.active = app
                .tabs
                .iter()
                .position(|_| true)
                .unwrap_or(0)
                .min(app.tabs.len().saturating_sub(1));
        } else {
            app.active = index;
            app.home = None;
            app.update_destination();
        }
    }
    if let Some((from, to)) = reorder
        && from != to
        && from < app.tabs.len()
        && to < app.tabs.len()
    {
        let tab = app.tabs.remove(from);
        app.tabs.insert(to, tab);
        app.active = to;
    }
    if let Some(index) = close {
        app.close_tab(index);
    }
}

fn pinned_tab(ui: &mut Ui, icon: &str, label: &str, selected: bool) -> bool {
    let palette = Palette::of(ui.ctx());
    let font = if selected {
        theme::medium(12.5)
    } else {
        theme::regular(12.5)
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        font,
        if selected { palette.text } else { palette.text_secondary },
    );
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 38.0, 28.0), Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 8, palette.well);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 8, palette.fill);
    }
    ui.painter().text(
        pos2(rect.min.x + 15.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        if selected {
            theme::icon_fill(13.5)
        } else {
            theme::regular(13.5)
        },
        if selected {
            palette.accent
        } else {
            palette.text_tertiary
        },
    );
    ui.painter().galley(
        pos2(rect.min.x + 28.0, rect.center().y - galley.size().y / 2.0),
        galley,
        Color32::PLACEHOLDER,
    );
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

fn content_area(app: &mut App, ui: &mut Ui) {
    match app.home {
        Some(Home::Assistant) => {
            crate::views::assistant::show(app, ui);
            return;
        }
        Some(Home::Connections) => {
            crate::views::connections::show(app, ui);
            return;
        }
        Some(Home::Today) => {
            crate::views::briefing::show(app, ui);
            return;
        }
        None => {}
    }
    if app.tabs.is_empty() {
        empty(app, ui);
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    app.active = index;
    if matches!(app.tabs[index].kind, TabKind::Conflicts(_)) {
        crate::views::conflicts::show(app, ui, index);
        return;
    }
    let is_history = matches!(app.tabs[index].kind, TabKind::History { .. });
    if is_history {
        crate::views::git::history_tab(app, ui, index);
        return;
    }
    match &app.tabs[index].kind {
        TabKind::Recordings => {
            crate::views::recordings::show(app, ui);
            return;
        }
        TabKind::Recording(_) => {
            crate::views::recording::show(app, ui, index);
            return;
        }
        TabKind::PluginPage { plugin, id, .. } => {
            let (plugin, id) = (*plugin, id.clone());
            app.with_plugin_context(|plugins, cx| plugins.with(plugin, cx, |p, host| p.page_ui(&id, ui, host)));
            return;
        }
        TabKind::Settings => {
            crate::views::settings::show(app, ui);
            return;
        }
        TabKind::Empty => {
            empty(app, ui);
            return;
        }
        _ => {}
    }
    let bookmarked = app.active_path().is_some_and(|p| app.is_bookmarked(&p));
    let App {
        tabs,
        vault,
        media,
        actions,
        plugins,
        requests,
        settings,
        dark,
        ..
    } = app;
    let Some(vault) = vault.as_ref() else {
        return;
    };
    let tab = &mut tabs[index];
    match &mut tab.kind {
        TabKind::Note(note) => {
            if let Some(pending) = crate::plugins::pending_for(&note.path)
                && !crate::views::review::note(ui, &pending, &note.text, actions)
            {
                return;
            }
            let mut cx = editor::Cx {
                vault,
                media,
                actions,
                plugins,
                font_size: settings.editor_font_size,
                readable: settings.readable_width,
                split_ratio: settings.split_ratio,
                split_sync: settings.split_sync,
                dark: *dark,
                requests,
                bookmarked,
            };
            editor::show(ui, note, &mut cx);
        }
        TabKind::Plugin { path, plugin, view, .. } => {
            let plugin_id = plugins
                .plugins
                .get(*plugin)
                .map(|p| p.manifest.id.clone())
                .unwrap_or_default();
            let palette = Palette::of(ui.ctx());
            let mut open_markdown = false;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(path.as_str())
                        .font(theme::regular(12.5))
                        .color(palette.text_tertiary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if path.ends_with(".md")
                        && widgets::Button::new(t("center.open_as_markdown"))
                            .icon(icons::FILE_TEXT)
                            .small()
                            .show(ui)
                            .clicked()
                    {
                        open_markdown = true;
                    }
                });
            });
            ui.add_space(4.0);
            if let Some(view) = view {
                let mut cx = plugins::Context {
                    vault,
                    media,
                    actions,
                    active_file: Some(path.clone()),
                    has_editor: false,
                    dark: *dark,
                };
                let mut bridge = plugins::Bridge { cx: &mut cx, plugin_id };
                view.ui(ui, &mut bridge);
            }
            if open_markdown {
                let path = path.clone();
                app.open_markdown_view(&path);
            }
        }
        TabKind::File(path) => {
            let path = path.clone();
            file_view(ui, vault, media, &path);
        }
        TabKind::Graph(graph) => {
            page_header(ui, t("center.graph"), t("center.graph_hint"));
            ui.add_space(8.0);
            graph.controls(ui);
            ui.add_space(8.0);
            graph.show(ui, vault, None, actions);
        }
        _ => {}
    }
}

fn file_view(ui: &mut Ui, vault: &sooth_vault::Vault, media: &mut crate::media::Media, path: &str) {
    let palette = Palette::of(ui.ctx());
    let abs = vault.abs(path);
    page_header(ui, sooth_vault::name_of(path), path);
    ui.add_space(10.0);
    match FileKind::of(path) {
        FileKind::Image => {
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                media.image_widget(ui, path, &abs, None, None);
            });
        }
        FileKind::Audio => {
            let width = ui.available_width().min(720.0);
            media.audio_widget(ui, path, &abs, width);
        }
        _ => {
            Frame::new()
                .fill(palette.fill)
                .corner_radius(12)
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(t("center.unsupported_file"))
                            .font(theme::regular(13.5))
                            .color(palette.text_secondary),
                    );
                    ui.add_space(8.0);
                    if widgets::Button::primary(t("center.open_external"))
                        .icon(icons::ARROW_SQUARE_OUT)
                        .show(ui)
                        .clicked()
                    {
                        crate::media::open_external(&abs);
                    }
                });
        }
    }
}

fn empty(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.22).max(20.0));
        ui.label(
            RichText::new(icons::NOTE)
                .font(theme::regular(40.0))
                .color(palette.text_tertiary),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(t("center.no_note_open"))
                .font(theme::semibold(17.0))
                .color(palette.text_secondary),
        );
        ui.add_space(14.0);
        for (id, label, keys) in [
            ("new-note", t("center.create_note"), "Ctrl+N"),
            ("switcher", t("center.open_file"), "Ctrl+O"),
            ("daily", t("center.today_note"), "Ctrl+Shift+D"),
            ("palette", t("center.command_palette"), "Ctrl+P"),
        ] {
            let response = ui
                .add(
                    egui::Label::new(
                        RichText::new(format!("{label}  ·  {keys}"))
                            .font(theme::regular(13.5))
                            .color(palette.accent),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand);
            if response.clicked() {
                crate::commands::run(app, &ctx, id);
            }
            ui.add_space(4.0);
        }
        if !app.recent.is_empty() {
            ui.add_space(18.0);
            ui.label(
                RichText::new(t("center.recent"))
                    .font(theme::medium(13.0))
                    .color(palette.text_tertiary),
            );
            ui.add_space(4.0);
            let recent: Vec<String> = app
                .recent
                .iter()
                .filter(|r| app.vault.as_ref().is_some_and(|v| v.files.contains_key(*r)))
                .take(6)
                .cloned()
                .collect();
            for path in recent {
                if ui
                    .add(
                        egui::Label::new(
                            RichText::new(sooth_vault::stem_of(&path))
                                .font(theme::regular(13.0))
                                .color(palette.text_secondary),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                {
                    app.open_path(&path, false);
                }
            }
        }
    });
}

fn status_bar(app: &mut App, ui: &mut Ui) {
    if app.home.is_some() {
        return;
    }
    let palette = Palette::of(ui.ctx());
    let font = theme::regular(11.5);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        if let Some(path) = app.active_path() {
            let backlinks = app.vault.as_ref().map(|v| {
                let mut sources: Vec<&str> = v.backlinks_of(&path).iter().map(|b| b.source.as_str()).collect();
                sources.dedup();
                sources.len()
            });
            if let Some(count) = backlinks {
                let response = ui
                    .add(
                        egui::Label::new(
                            RichText::new(format!("{} {}", icons::LINK, tn("center.mentions", count as u64, &[])))
                                .font(font.clone())
                                .color(palette.text_tertiary),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked() {
                    app.settings.right_open = true;
                    app.right = crate::app::RightPanel::Backlinks;
                }
            }
        }
        if let Some(crate::workspace::Tab {
            kind: TabKind::Note(note),
            ..
        }) = app.tabs.get(app.active)
        {
            let words = note
                .text
                .split_whitespace()
                .filter(|w| w.chars().any(char::is_alphanumeric))
                .count();
            ui.label(
                RichText::new(tn("center.words", words as u64, &[]))
                    .font(font.clone())
                    .color(palette.text_tertiary),
            );
            ui.label(
                RichText::new(tn("center.characters", note.text.chars().count() as u64, &[]))
                    .font(font.clone())
                    .color(palette.text_tertiary),
            );
            ui.label(
                RichText::new(tf("center.line", &[("line", &(note.cursor_line + 1))]))
                    .font(font.clone())
                    .color(palette.text_tertiary),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(vault) = &app.vault {
                ui.label(
                    RichText::new(tf(
                        "center.vault_stats",
                        &[("notes", &vault.notes.len()), ("files", &vault.files.len())],
                    ))
                    .font(font.clone())
                    .color(palette.text_tertiary),
                );
            }
            if !app.recording.is_idle() {
                widgets::pulsing_dot(ui, palette.red, 3.0);
            }
            if app.sync.busy() {
                ui.label(
                    RichText::new(t("center.syncing"))
                        .font(font.clone())
                        .color(palette.text_tertiary),
                );
            }
        });
    });
}
