use egui::{Align, Align2, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::{App, RightPanel};
use crate::i18n::t;
use crate::plugins::HostAction;
use crate::workspace::TabKind;

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    egui::Panel::right("right-sidebar")
        .resizable(true)
        .default_size(app.settings.right_width)
        .size_range(240.0..=440.0)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(palette.well)
                .corner_radius(10)
                .stroke(egui::Stroke::new(1.0, palette.rim))
                .outer_margin(Margin {
                    left: 0,
                    right: 6,
                    top: 6,
                    bottom: 6,
                })
                .inner_margin(Margin::same(8)),
        )
        .show(ui, |ui| {
            ui.set_max_width(ui.available_width());
            tabs(app, ui);
            ui.add_space(8.0);
            match app.right.clone() {
                RightPanel::Assistant => crate::views::chat::show(app, ui),
                RightPanel::Backlinks => backlinks(app, ui),
                RightPanel::Outline => outline(app, ui),
                RightPanel::Graph => local_graph(app, ui),
                RightPanel::Plugin(index, id) => plugin_panel(app, ui, index, &id),
            }
        });
}

fn tabs(app: &mut App, ui: &mut Ui) {
    let mut items: Vec<(RightPanel, String, String)> = vec![
        (
            RightPanel::Assistant,
            icons::SPARKLE.into(),
            t("right.assistant").into(),
        ),
        (RightPanel::Backlinks, icons::LINK.into(), t("right.backlinks").into()),
        (
            RightPanel::Outline,
            icons::LIST_BULLETS.into(),
            t("right.outline").into(),
        ),
        (RightPanel::Graph, icons::GRAPH.into(), t("right.local_graph").into()),
    ];
    for (index, panel) in app.plugins.all_panels() {
        items.push((
            RightPanel::Plugin(index, panel.id.clone()),
            panel.icon.clone(),
            panel.title.clone(),
        ));
    }
    let selected = items.iter().position(|(panel, _, _)| *panel == app.right).unwrap_or(0);
    let specs: Vec<(&str, &str, bool)> = items
        .iter()
        .map(|(_, icon, label)| (icon.as_str(), label.as_str(), false))
        .collect();
    if let Some(index) = widgets::icon_tabs(ui, "right-tabs", &specs, selected) {
        app.right = items[index].0.clone();
    }
}

fn title(ui: &mut Ui, text: &str, count: Option<usize>) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        ui.label(RichText::new(text).font(theme::medium(13.5)).color(palette.text));
        if let Some(count) = count {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(count.to_string())
                        .font(theme::mono(11.0))
                        .color(palette.text_tertiary),
                );
            });
        }
    });
}

fn snippet(content: &str, line: usize) -> String {
    let text = content.lines().nth(line).unwrap_or_default().trim();
    let mut out: String = text.chars().take(220).collect();
    if text.chars().count() > 220 {
        out.push('…');
    }
    out
}

fn backlinks(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let Some(path) = app.active_path() else {
        widgets::empty_state(ui, icons::LINK, t("right.no_note_open"), "");
        return;
    };
    let Some(vault) = &app.vault else {
        return;
    };
    let mut actions = Vec::new();
    let backlinks = vault.backlinks_of(&path).to_vec();
    let outgoing = vault.outgoing(&path);
    let id = ui.scope_id().with("show-unlinked");
    let mut show_unlinked = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    ScrollArea::vertical()
        .id_salt("backlinks")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut sources: Vec<String> = backlinks.iter().map(|b| b.source.clone()).collect();
            sources.dedup();
            title(ui, t("right.linked_mentions"), Some(sources.len()));
            if sources.is_empty() {
                ui.label(
                    RichText::new(t("right.no_backlinks"))
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
            }
            for source in &sources {
                let content = vault.notes.get(source).map(|n| n.content.as_str()).unwrap_or("");
                source_card(ui, &palette, source, &mut actions, |ui, actions| {
                    for backlink in backlinks.iter().filter(|b| &b.source == source).take(4) {
                        let response = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(snippet(content, backlink.link.line))
                                        .font(theme::regular(12.0))
                                        .color(palette.text_secondary),
                                )
                                .wrap()
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if response.clicked() {
                            actions.push(HostAction::ScrollTo {
                                path: source.clone(),
                                line: backlink.link.line,
                            });
                        }
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                title(ui, t("right.unlinked_mentions"), None);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::toggle(ui, &mut show_unlinked);
                });
            });
            if show_unlinked {
                let mentions = vault.unlinked_mentions(&path, 40);
                if mentions.is_empty() {
                    ui.label(
                        RichText::new(t("right.nothing_found"))
                            .font(theme::regular(12.0))
                            .color(palette.text_tertiary),
                    );
                }
                for (source, line, text) in mentions.iter() {
                    let line = *line;
                    source_card(ui, &palette, source, &mut actions, |ui, actions| {
                        let response = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(text)
                                        .font(theme::regular(12.0))
                                        .color(palette.text_secondary),
                                )
                                .wrap()
                                .sense(Sense::click()),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand);
                        if response.clicked() {
                            actions.push(HostAction::ScrollTo {
                                path: source.clone(),
                                line,
                            });
                        }
                    });
                }
            }
            ui.add_space(10.0);
            let resolved: Vec<_> = outgoing.iter().filter(|(_, r)| r.is_some()).collect();
            let unresolved: Vec<_> = outgoing
                .iter()
                .filter(|(l, r)| r.is_none() && !l.target.is_empty())
                .collect();
            title(ui, t("right.outgoing_links"), Some(resolved.len()));
            let mut seen = std::collections::HashSet::new();
            for (link, target) in resolved {
                let Some(target) = target else {
                    continue;
                };
                if !seen.insert(target.clone()) {
                    continue;
                }
                link_row(
                    ui,
                    &palette,
                    icons::FILE_TEXT,
                    sooth_vault::stem_of(target),
                    false,
                    || {
                        actions.push(HostAction::Open {
                            path: target.clone(),
                            new_tab: false,
                        })
                    },
                );
                let _ = link;
            }
            if !unresolved.is_empty() {
                ui.add_space(6.0);
                title(ui, t("right.not_created_yet"), Some(unresolved.len()));
                for (link, _) in unresolved {
                    if !seen.insert(link.target.clone()) {
                        continue;
                    }
                    link_row(ui, &palette, icons::FILE_DASHED, &link.target, true, || {
                        actions.push(HostAction::OpenLink {
                            link: link.target.clone(),
                            from: path.clone(),
                            new_tab: false,
                        })
                    });
                }
            }
            if let Some(note) = vault.notes.get(&path) {
                ui.add_space(10.0);
                title(ui, t("right.info"), None);
                let words = note.content.split_whitespace().count();
                let info = [
                    (t("right.words"), words.to_string()),
                    (t("right.characters"), note.content.chars().count().to_string()),
                    (
                        t("right.tasks"),
                        format!("{}/{}", note.meta.tasks_done, note.meta.tasks_total),
                    ),
                    (t("right.tags"), note.meta.tag_names().join(", ")),
                ];
                for (label, value) in info {
                    if value.is_empty() {
                        continue;
                    }
                    egui::containers::Sides::new().shrink_right().wrap().show(
                        ui,
                        |ui| {
                            ui.label(
                                RichText::new(label)
                                    .font(theme::regular(12.0))
                                    .color(palette.text_tertiary),
                            );
                        },
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(value)
                                        .font(theme::regular(12.0))
                                        .color(palette.text_secondary),
                                )
                                .wrap(),
                            );
                        },
                    );
                }
            }
        });
    ui.data_mut(|d| d.insert_temp(id, show_unlinked));
    app.actions.extend(actions);
}

fn source_card(
    ui: &mut Ui,
    palette: &Palette,
    source: &str,
    actions: &mut Vec<HostAction>,
    body: impl FnOnce(&mut Ui, &mut Vec<HostAction>),
) {
    Frame::new()
        .fill(palette.surface)
        .stroke(egui::Stroke::new(1.0, palette.rim))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let response = ui
                .add(
                    egui::Label::new(
                        RichText::new(sooth_vault::stem_of(source))
                            .font(theme::semibold(12.5))
                            .color(palette.text),
                    )
                    .sense(Sense::click()),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(source);
            if response.clicked() {
                actions.push(HostAction::Open {
                    path: source.to_string(),
                    new_tab: ui.input(|i| i.modifiers.command),
                });
            }
            body(ui, actions);
        });
    ui.add_space(6.0);
}

fn link_row(ui: &mut Ui, palette: &Palette, icon: &str, label: &str, dim: bool, on_click: impl FnOnce()) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 6, palette.fill);
    }
    ui.painter().text(
        pos2(rect.min.x + 10.0, rect.center().y),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(13.0),
        palette.text_tertiary,
    );
    widgets::text_truncated(
        ui.painter(),
        pos2(rect.min.x + 24.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::regular(12.5),
        if dim { palette.text_tertiary } else { palette.accent },
        rect.width() - 32.0,
    );
    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
        on_click();
    }
}

type Headings = Vec<sooth_vault::parse::Heading>;

static OUTLINES: crate::memo::SharedCache<Headings> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(crate::memo::TextCache::new(8)));

fn outline(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let Some(path) = app.active_path() else {
        widgets::empty_state(ui, icons::LIST_BULLETS, t("right.no_note_open"), "");
        return;
    };
    let headings = match app.tabs.get(app.active).map(|t| &t.kind) {
        Some(TabKind::Note(note)) => crate::memo::cached(&OUTLINES, crate::memo::key_of(&note.text), || {
            sooth_vault::parse::parse_note(&note.text).headings
        })
        .as_ref()
        .clone(),
        _ => app
            .vault
            .as_ref()
            .and_then(|v| v.notes.get(&path))
            .map(|n| n.meta.headings.clone())
            .unwrap_or_default(),
    };
    let current_line = match app.tabs.get(app.active).map(|t| &t.kind) {
        Some(TabKind::Note(note)) => note.cursor_line,
        _ => 0,
    };
    let active_heading = headings.iter().rposition(|h| h.line <= current_line);
    title(ui, t("right.outline"), Some(headings.len()));
    let mut target = None;
    ScrollArea::vertical()
        .id_salt("outline")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if headings.is_empty() {
                ui.label(
                    RichText::new(t("right.no_headings"))
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
            }
            let min_level = headings.iter().map(|h| h.level).min().unwrap_or(1);
            for (index, heading) in headings.iter().enumerate() {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                let is_active = active_heading == Some(index);
                if is_active {
                    ui.painter().rect_filled(rect, 6, palette.accent_soft);
                } else if response.hovered() {
                    ui.painter().rect_filled(rect, 6, palette.fill);
                }
                let x = rect.min.x + 8.0 + (heading.level - min_level) as f32 * 14.0;
                widgets::text_truncated(
                    ui.painter(),
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    &heading.text,
                    if heading.level == min_level {
                        theme::medium(12.5)
                    } else {
                        theme::regular(12.5)
                    },
                    if is_active { palette.accent } else { palette.text },
                    rect.max.x - x - 8.0,
                );
                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                    target = Some(heading.line);
                }
            }
        });
    if let Some(line) = target
        && let Some(TabKind::Note(note)) = app.tabs.get_mut(app.active).map(|t| &mut t.kind)
    {
        note.scroll_to_line = Some(line);
    }
}

fn local_graph(app: &mut App, ui: &mut Ui) {
    let center = app.active_path();
    app.local_graph.controls(ui);
    ui.add_space(6.0);
    let Some(vault) = &app.vault else {
        return;
    };
    let mut actions = Vec::new();
    app.local_graph.show(ui, vault, center.as_deref(), &mut actions);
    app.actions.extend(actions);
}

fn plugin_panel(app: &mut App, ui: &mut Ui, index: usize, id: &str) {
    let id = id.to_string();
    app.with_plugin_context(|plugins, cx| plugins.with(index, cx, |plugin, host| plugin.panel_ui(&id, ui, host)));
}
