use std::collections::HashMap;
use std::sync::Arc;

use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2,
    vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{PreviewRequest, icons, widgets};
use sooth_sync::{Credentials, Git, InProgress, Segment};
use sooth_vault::FileKind;

use crate::app::App;
use crate::i18n::{t, tf, tn};
use crate::services::sync::Operation;
use crate::views::center::page_header;
use crate::workspace::TabKind;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Choice {
    Unset,
    Ours,
    Theirs,
    Both,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Text,
    Plugin,
    Image,
    Binary,
}

type Merged = Result<(Arc<Vec<u8>>, String), String>;

pub struct ConflictFile {
    vault_path: String,
    base: Option<Arc<Vec<u8>>>,
    ours: Option<Arc<Vec<u8>>>,
    theirs: Option<Arc<Vec<u8>>>,
    kind: Kind,
    segments: Vec<Segment>,
    choices: Vec<Choice>,
    result: String,
    merged: Option<Merged>,
    stamp: u64,
}

#[derive(Default)]
pub struct ConflictsState {
    pub selected: Option<String>,
    files: HashMap<String, ConflictFile>,
    resolved: Vec<String>,
    stamp: u64,
}

impl ConflictsState {
    pub fn focus(selected: Option<String>) -> Self {
        Self {
            selected,
            ..Default::default()
        }
    }
}

fn git_for(app: &App) -> Option<Git> {
    let vault = app.vault.as_ref()?;
    Some(Git::new(
        &vault.root,
        &app.sync_ui.settings,
        Credentials {
            token: app.settings.github_token.clone(),
        },
    ))
}

fn assemble(segments: &[Segment], choices: &[Choice]) -> String {
    let mut out = String::new();
    let mut hunk = 0;
    for segment in segments {
        match segment {
            Segment::Common(text) => out.push_str(text),
            Segment::Conflict { ours, theirs, .. } => {
                match choices.get(hunk).copied().unwrap_or(Choice::Unset) {
                    Choice::Ours => out.push_str(ours),
                    Choice::Theirs => out.push_str(theirs),
                    Choice::Both => {
                        out.push_str(ours);
                        if !ours.ends_with('\n') && !ours.is_empty() {
                            out.push('\n');
                        }
                        out.push_str(theirs);
                    }
                    Choice::Unset => {
                        out.push_str("<<<<<<< local\n");
                        out.push_str(ours);
                        out.push_str("=======\n");
                        out.push_str(theirs);
                        out.push_str(">>>>>>> remota\n");
                    }
                }
                hunk += 1;
            }
        }
    }
    out
}

fn load(app: &mut App, repo_path: &str, stamp: u64) -> Option<ConflictFile> {
    let git = git_for(app)?;
    let versions = git.conflict_versions(repo_path);
    let vault_path = git.vault_path(repo_path);
    let reference = versions.ours.as_deref().or(versions.theirs.as_deref()).unwrap_or(&[]);
    let kind = if app.plugins.handles_content(&vault_path, reference) {
        Kind::Plugin
    } else {
        match FileKind::of(&vault_path) {
            FileKind::Image => Kind::Image,
            _ if std::str::from_utf8(reference).is_ok() => Kind::Text,
            _ => Kind::Binary,
        }
    };
    let mut segments = Vec::new();
    if kind == Kind::Text
        && let (Some(ours), Some(theirs)) = (&versions.ours, &versions.theirs)
    {
        let base = versions.base.clone().unwrap_or_default();
        match git.merge_text(&base, ours, theirs) {
            Ok(text) => segments = sooth_sync::parse_conflicts(&text),
            Err(err) => app.error(err),
        }
    }
    let hunks = segments
        .iter()
        .filter(|s| matches!(s, Segment::Conflict { .. }))
        .count();
    let choices = vec![Choice::Unset; hunks];
    let result = assemble(&segments, &choices);
    Some(ConflictFile {
        vault_path,
        base: versions.base.map(Arc::new),
        ours: versions.ours.map(Arc::new),
        theirs: versions.theirs.map(Arc::new),
        kind,
        segments,
        choices,
        result,
        merged: None,
        stamp,
    })
}

fn resolve(app: &mut App, repo_path: &str, content: Option<Vec<u8>>) {
    let Some(git) = git_for(app) else {
        return;
    };
    match git.resolve(repo_path, content.as_deref()) {
        Ok(()) => {
            let vault_path = git.vault_path(repo_path);
            app.sync_ui.conflicts.retain(|c| c != repo_path);
            if let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(app.active).map(|t| &mut t.kind) {
                state.files.remove(repo_path);
                state.resolved.push(repo_path.to_string());
                state.selected = app.sync_ui.conflicts.first().cloned();
            }
            if let Some(vault) = &mut app.vault {
                vault.refresh(&vault_path);
            }
            app.notify(tf(
                "conflicts.resolved_file",
                &[("name", &sooth_vault::name_of(&vault_path))],
            ));
            app.refresh_git_status();
        }
        Err(err) => app.error(err),
    }
}

fn side_label(ui: &mut Ui, title: &str, detail: &str, color: Color32) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        widgets::dot(ui, color, 4.0);
        ui.label(RichText::new(title).font(theme::semibold(13.5)).color(palette.text));
        ui.label(
            RichText::new(detail)
                .font(theme::regular(12.0))
                .color(palette.text_secondary),
        );
    });
}

fn size_text(data: &Option<Arc<Vec<u8>>>) -> String {
    match data {
        None => t("conflicts.deleted").to_string(),
        Some(bytes) if bytes.len() >= 1024 * 1024 => format!("{:.1} MB", bytes.len() as f64 / 1048576.0),
        Some(bytes) if bytes.len() >= 1024 => format!("{} KB", bytes.len() / 1024),
        Some(bytes) => format!("{} bytes", bytes.len()),
    }
}

pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let palette = Palette::of(ui.ctx());
    let conflicts = app.sync_ui.conflicts.clone();
    let in_progress = app.sync_ui.status.as_ref().and_then(|s| s.in_progress);
    let busy = app.sync.busy();
    let subtitle = match (conflicts.len(), in_progress) {
        (0, Some(_)) => t("conflicts.all_resolved").to_string(),
        (0, None) => t("conflicts.none_pending_sentence").to_string(),
        (n, Some(InProgress::Rebase)) => tn("conflicts.files_rebase", n as u64, &[]),
        (n, _) => tn("conflicts.files_merge", n as u64, &[]),
    };
    let mut action: Option<Operation> = None;
    page_header(ui, t("conflicts.title"), &subtitle);
    ui.label(
        RichText::new(t("conflicts.explanation"))
            .font(theme::regular(13.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            if in_progress.is_some()
                && widgets::Button::new(t("conflicts.undo_sync"))
                    .icon(icons::ARROW_COUNTER_CLOCKWISE)
                    .enabled(!busy)
                    .show(ui)
                    .on_hover_text(t("conflicts.undo_sync_tooltip"))
                    .clicked()
            {
                action = Some(Operation::Abort);
            }
            if widgets::Button::primary(t("conflicts.finish_sync"))
                .icon(icons::CHECK)
                .enabled(conflicts.is_empty() && in_progress.is_some() && !busy)
                .show(ui)
                .on_hover_text(t("conflicts.finish_sync_tooltip"))
                .clicked()
            {
                action = Some(Operation::Continue);
            }
        });
    });
    ui.add_space(12.0);
    if let Some(operation) = action {
        app.run_sync(operation);
    }
    let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(index).map(|t| &mut t.kind) else {
        return;
    };
    if state.selected.as_ref().is_none_or(|s| !conflicts.contains(s)) {
        state.selected = conflicts.first().cloned();
    }
    let selected = state.selected.clone();
    let resolved = state.resolved.clone();
    let available = ui.available_rect_before_wrap();
    let list_width = 260.0f32.min(available.width() * 0.3);
    let list_rect = egui::Rect::from_min_size(available.min, vec2(list_width, available.height()));
    let detail_rect = egui::Rect::from_min_max(pos2(list_rect.max.x + 16.0, available.min.y), available.max);
    let mut pick = None;
    ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
        Frame::new()
            .fill(palette.well)
            .corner_radius(18)
            .stroke(Stroke::new(1.0, palette.rim))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_min_height(list_rect.height() - 18.0);
                ui.set_width(ui.available_width());
                ScrollArea::vertical().id_salt("conflict-list").show(ui, |ui| {
                    for repo in &conflicts {
                        let is_selected = selected.as_deref() == Some(repo.as_str());
                        let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                        if is_selected {
                            sooth_api::glass::panel(ui.painter(), rect, 14, palette.selected(), &palette, true);
                        } else if response.hovered() {
                            ui.painter().rect_filled(rect, 14, palette.fill);
                        }
                        let name = repo.rsplit('/').next().unwrap_or(repo);
                        let folder = repo.rsplit_once('/').map(|(f, _)| f).unwrap_or("");
                        ui.painter().text(
                            pos2(rect.min.x + 20.0, rect.center().y),
                            Align2::CENTER_CENTER,
                            icons::WARNING,
                            theme::icon_fill(15.0),
                            palette.orange,
                        );
                        let clip = ui.painter().with_clip_rect(egui::Rect::from_min_max(
                            pos2(rect.min.x + 34.0, rect.min.y),
                            pos2(rect.max.x - 8.0, rect.max.y),
                        ));
                        clip.text(
                            pos2(rect.min.x + 38.0, rect.min.y + 17.0),
                            Align2::LEFT_CENTER,
                            name,
                            theme::medium(13.0),
                            palette.text,
                        );
                        clip.text(
                            pos2(rect.min.x + 38.0, rect.min.y + 35.0),
                            Align2::LEFT_CENTER,
                            if folder.is_empty() { "/" } else { folder },
                            theme::regular(11.5),
                            palette.text_secondary,
                        );
                        if response
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(repo)
                            .clicked()
                        {
                            pick = Some(repo.clone());
                        }
                        ui.add_space(2.0);
                    }
                    if !resolved.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(t("conflicts.resolved"))
                                .font(theme::medium(12.5))
                                .color(palette.text_secondary),
                        );
                        for repo in &resolved {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(icons::CHECK_CIRCLE)
                                        .font(theme::icon_fill(13.0))
                                        .color(palette.green),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(repo.rsplit('/').next().unwrap_or(repo))
                                            .font(theme::regular(12.5))
                                            .color(palette.text_secondary),
                                    )
                                    .truncate(),
                                );
                            });
                        }
                    }
                });
            });
    });
    if let Some(repo) = pick
        && let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(index).map(|t| &mut t.kind)
    {
        state.selected = Some(repo);
    }
    ui.scope_builder(egui::UiBuilder::new().max_rect(detail_rect), |ui| {
        let Some(repo) = selected else {
            ui.add_space(40.0);
            widgets::empty_state(
                ui,
                icons::CHECK_CIRCLE,
                t("conflicts.none_pending"),
                if in_progress.is_some() {
                    t("conflicts.click_finish")
                } else {
                    ""
                },
            );
            return;
        };
        detail(app, ui, index, &repo);
    });
    ui.allocate_rect(available, Sense::hover());
}

fn detail(app: &mut App, ui: &mut Ui, index: usize, repo: &str) {
    let palette = Palette::of(ui.ctx());
    let loaded = matches!(app.tabs.get(index).map(|t| &t.kind), Some(TabKind::Conflicts(state)) if state.files.contains_key(repo));
    if !loaded {
        let stamp = match app.tabs.get_mut(index).map(|t| &mut t.kind) {
            Some(TabKind::Conflicts(state)) => {
                state.stamp += 1;
                state.stamp
            }
            _ => return,
        };
        let Some(file) = load(app, repo, stamp) else {
            return;
        };
        if let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(index).map(|t| &mut t.kind) {
            state.files.insert(repo.to_string(), file);
        }
    }
    let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(index).map(|t| &mut t.kind) else {
        return;
    };
    let Some(file) = state.files.get_mut(repo) else {
        return;
    };
    let mut decision: Option<Option<Vec<u8>>> = None;
    let mut want_merge = false;
    let kind = file.kind;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(sooth_vault::name_of(&file.vault_path))
                    .font(theme::semibold(17.0))
                    .color(palette.text),
            );
            ui.label(
                RichText::new(&file.vault_path)
                    .font(theme::regular(12.0))
                    .color(palette.text_secondary),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if widgets::Button::new(t("conflicts.keep_remote"))
                .small()
                .show(ui)
                .clicked()
            {
                decision = Some(file.theirs.as_ref().map(|d| d.to_vec()));
            }
            if widgets::Button::new(t("conflicts.keep_mine"))
                .small()
                .show(ui)
                .clicked()
            {
                decision = Some(file.ours.as_ref().map(|d| d.to_vec()));
            }
            if kind == Kind::Plugin
                && file.ours.is_some()
                && file.theirs.is_some()
                && widgets::Button::primary(t("conflicts.merge_both"))
                    .icon(icons::SPARKLE)
                    .small()
                    .show(ui)
                    .on_hover_text(t("conflicts.merge_both_tooltip"))
                    .clicked()
            {
                want_merge = true;
            }
        });
    });
    ui.add_space(10.0);
    let (base, ours, theirs) = (file.base.clone(), file.ours.clone(), file.theirs.clone());
    let vault_path = file.vault_path.clone();
    let stamp = file.stamp;
    match kind {
        Kind::Text => text_detail(ui, file, &mut decision),
        Kind::Plugin | Kind::Image | Kind::Binary => {}
    }
    if want_merge && let (Some(ours_data), Some(theirs_data)) = (&ours, &theirs) {
        let result = app
            .with_plugin_context(|plugins, cx| {
                plugins.merge(
                    &vault_path,
                    base.as_deref().map(|b| b.as_slice()),
                    ours_data,
                    theirs_data,
                    cx,
                )
            })
            .flatten();
        let merged = match result {
            Some(Ok(outcome)) => Ok((Arc::new(outcome.data), outcome.summary)),
            Some(Err(err)) => Err(err),
            None => Err(t("conflicts.no_plugin_merge").to_string()),
        };
        if let Some(TabKind::Conflicts(state)) = app.tabs.get_mut(index).map(|t| &mut t.kind)
            && let Some(file) = state.files.get_mut(repo)
        {
            file.merged = Some(merged);
        }
    }
    if matches!(kind, Kind::Plugin | Kind::Image | Kind::Binary) {
        let merged = match app.tabs.get(index).map(|t| &t.kind) {
            Some(TabKind::Conflicts(state)) => state.files.get(repo).and_then(|f| f.merged.clone()),
            _ => None,
        };
        ScrollArea::vertical()
            .id_salt(("conflict-detail", repo))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(merged) = &merged {
                    match merged {
                        Ok((data, summary)) => {
                            Frame::new()
                                .fill(palette.accent_soft)
                                .corner_radius(16)
                                .inner_margin(Margin::symmetric(14, 12))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(icons::SPARKLE)
                                                .font(theme::icon_fill(15.0))
                                                .color(palette.accent),
                                        );
                                        ui.label(
                                            RichText::new(t("conflicts.merge_result"))
                                                .font(theme::semibold(13.5))
                                                .color(palette.text),
                                        );
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if widgets::Button::primary(t("conflicts.use_merge"))
                                                .icon(icons::CHECK)
                                                .small()
                                                .show(ui)
                                                .clicked()
                                            {
                                                decision = Some(Some(data.to_vec()));
                                            }
                                        });
                                    });
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(summary)
                                                .font(theme::regular(12.5))
                                                .color(palette.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(8.0);
                                    let width = ui.available_width();
                                    preview_side(
                                        app,
                                        ui,
                                        kind,
                                        &format!("conflict:{stamp}:merged:{repo}"),
                                        &vault_path,
                                        Some(data.clone()),
                                        width,
                                    );
                                });
                            ui.add_space(12.0);
                        }
                        Err(err) => {
                            ui.label(RichText::new(err).font(theme::regular(12.5)).color(palette.red));
                            ui.add_space(8.0);
                        }
                    }
                }
                let width = ((ui.available_width() - 16.0) / 2.0).max(160.0);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        side_label(
                            ui,
                            t("conflicts.your_version"),
                            &tf("conflicts.this_computer", &[("size", &size_text(&ours))]),
                            palette.accent,
                        );
                        ui.add_space(6.0);
                        preview_side(
                            app,
                            ui,
                            kind,
                            &format!("conflict:{stamp}:ours:{repo}"),
                            &vault_path,
                            ours.clone(),
                            width,
                        );
                    });
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        side_label(
                            ui,
                            t("conflicts.remote_version"),
                            &tf("conflicts.other_computer", &[("size", &size_text(&theirs))]),
                            palette.orange,
                        );
                        ui.add_space(6.0);
                        preview_side(
                            app,
                            ui,
                            kind,
                            &format!("conflict:{stamp}:theirs:{repo}"),
                            &vault_path,
                            theirs.clone(),
                            width,
                        );
                    });
                });
            });
    }
    if let Some(content) = decision {
        resolve(app, repo, content);
    }
}

fn preview_side(app: &mut App, ui: &mut Ui, kind: Kind, key: &str, path: &str, data: Option<Arc<Vec<u8>>>, width: f32) {
    let palette = Palette::of(ui.ctx());
    let Some(data) = data else {
        Frame::new()
            .fill(palette.well)
            .corner_radius(14)
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(width - 36.0);
                ui.label(
                    RichText::new(t("conflicts.deleted_in_version"))
                        .font(theme::regular(13.0))
                        .color(palette.text_secondary),
                );
            });
        return;
    };
    match kind {
        Kind::Plugin => {
            let request = PreviewRequest {
                key: key.to_string(),
                path: path.into(),
                data,
                width,
                max_height: 520.0,
            };
            let handled = app
                .with_plugin_context(|plugins, cx| plugins.preview(ui, &request, cx))
                .unwrap_or(false);
            if !handled {
                ui.label(RichText::new(t("conflicts.preview_unavailable")).color(palette.text_secondary));
            }
        }
        Kind::Image => {
            let ctx = ui.ctx().clone();
            if let Some(texture) = app.media.image_bytes(&ctx, key, &data) {
                let size = texture.size_vec2();
                let scale = (width / size.x.max(1.0)).min(1.0);
                ui.add(
                    egui::Image::new(&texture)
                        .fit_to_exact_size(size * scale)
                        .corner_radius(10),
                );
            } else {
                ui.label(RichText::new(t("conflicts.invalid_image")).color(palette.text_secondary));
            }
        }
        _ => {
            ui.label(
                RichText::new(tf("conflicts.binary_file", &[("size", &size_text(&Some(data)))]))
                    .color(palette.text_secondary),
            );
        }
    }
}

fn text_detail(ui: &mut Ui, file: &mut ConflictFile, decision: &mut Option<Option<Vec<u8>>>) {
    let palette = Palette::of(ui.ctx());
    if file.ours.is_none() || file.theirs.is_none() {
        let message = if file.ours.is_none() {
            t("conflicts.you_deleted")
        } else {
            t("conflicts.remote_deleted")
        };
        ui.label(
            RichText::new(message)
                .font(theme::regular(13.0))
                .color(palette.text_secondary),
        );
        return;
    }
    let total = file.choices.len();
    let done = file.choices.iter().filter(|c| **c != Choice::Unset).count();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(tf("conflicts.hunks_decided", &[("done", &done), ("total", &total)]))
                .font(theme::medium(13.0))
                .color(palette.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (choice, label) in [
                (Choice::Both, t("conflicts.all_both")),
                (Choice::Theirs, t("conflicts.all_remote")),
                (Choice::Ours, t("conflicts.all_mine")),
            ] {
                if widgets::Button::plain(label).small().show(ui).clicked() {
                    file.choices.iter_mut().for_each(|c| *c = choice);
                    changed = true;
                }
            }
        });
    });
    ui.add_space(8.0);
    let available = ui.available_height();
    ScrollArea::vertical()
        .id_salt(("conflict-text", &file.vault_path))
        .max_height(available - 230.0)
        .show(ui, |ui| {
            let mut hunk = 0;
            for segment in &file.segments {
                match segment {
                    Segment::Common(text) => {
                        let lines: Vec<&str> = text.lines().collect();
                        let shown: String = if lines.len() > 6 {
                            format!(
                                "{}\n{}\n{}",
                                lines[..2].join("\n"),
                                tn("conflicts.unchanged_lines", (lines.len() - 4) as u64, &[]),
                                lines[lines.len() - 2..].join("\n")
                            )
                        } else {
                            text.trim_end_matches('\n').to_string()
                        };
                        if !shown.trim().is_empty() {
                            ui.label(
                                RichText::new(shown)
                                    .font(theme::mono(12.0))
                                    .color(palette.text_tertiary),
                            );
                            ui.add_space(6.0);
                        }
                    }
                    Segment::Conflict { ours, theirs, .. } => {
                        let current = file.choices.get(hunk).copied().unwrap_or(Choice::Unset);
                        let width = ((ui.available_width() - 12.0) / 2.0).max(120.0);
                        ui.horizontal_top(|ui| {
                            for (side, text, color, choice) in [
                                (t("conflicts.your_version"), ours, palette.accent, Choice::Ours),
                                (t("conflicts.remote"), theirs, palette.orange, Choice::Theirs),
                            ] {
                                let picked = current == choice || current == Choice::Both;
                                let response = Frame::new()
                                    .fill(if picked {
                                        theme::tint(color, 28)
                                    } else {
                                        palette.surface
                                    })
                                    .stroke(Stroke::new(
                                        if picked { 1.5 } else { 1.0 },
                                        if picked { color } else { palette.rim },
                                    ))
                                    .corner_radius(14)
                                    .inner_margin(Margin::symmetric(12, 10))
                                    .show(ui, |ui| {
                                        ui.set_width(width - 24.0);
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                widgets::dot(ui, color, 3.5);
                                                ui.label(
                                                    RichText::new(side)
                                                        .font(theme::medium(12.5))
                                                        .color(palette.text_secondary),
                                                );
                                                if picked {
                                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                        ui.label(
                                                            RichText::new(icons::CHECK_CIRCLE)
                                                                .font(theme::icon_fill(14.0))
                                                                .color(color),
                                                        );
                                                    });
                                                }
                                            });
                                            let body = if text.trim().is_empty() {
                                                t("conflicts.empty").to_string()
                                            } else {
                                                text.trim_end_matches('\n').to_string()
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(body).font(theme::mono(12.5)).color(palette.text),
                                                )
                                                .wrap(),
                                            );
                                        });
                                    })
                                    .response
                                    .interact(Sense::click())
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(t("conflicts.click_to_use"));
                                if response.clicked() {
                                    if let Some(slot) = file.choices.get_mut(hunk) {
                                        *slot = choice;
                                    }
                                    changed = true;
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.add_space(2.0);
                            let both = current == Choice::Both;
                            if widgets::Button::new(if both {
                                t("conflicts.using_both")
                            } else {
                                t("conflicts.use_both")
                            })
                            .small()
                            .icon(icons::STACK)
                            .show(ui)
                            .clicked()
                            {
                                if let Some(slot) = file.choices.get_mut(hunk) {
                                    *slot = Choice::Both;
                                }
                                changed = true;
                            }
                        });
                        ui.add_space(12.0);
                        hunk += 1;
                    }
                }
            }
        });
    if changed {
        file.result = assemble(&file.segments, &file.choices);
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(t("conflicts.result"))
                .font(theme::medium(13.5))
                .color(palette.text),
        );
        ui.label(
            RichText::new(t("conflicts.result_hint"))
                .font(theme::regular(12.0))
                .color(palette.text_tertiary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let unresolved = file
                .result
                .lines()
                .any(|l| l.starts_with("<<<<<<<") || l.starts_with(">>>>>>>"));
            if widgets::Button::primary(t("conflicts.save_resolution"))
                .icon(icons::CHECK)
                .small()
                .enabled(!unresolved)
                .show(ui)
                .on_hover_text(if unresolved {
                    t("conflicts.decide_all_first")
                } else {
                    t("conflicts.save_resolution_tooltip")
                })
                .clicked()
            {
                *decision = Some(Some(file.result.clone().into_bytes()));
            }
        });
    });
    ui.add_space(4.0);
    ScrollArea::vertical()
        .id_salt(("conflict-result", &file.vault_path))
        .max_height(180.0)
        .show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut file.result)
                    .font(theme::mono(12.5))
                    .desired_width(f32::INFINITY)
                    .desired_rows(6),
            );
        });
}
