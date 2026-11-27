use egui::{Align, Align2, CursorIcon, Frame, Layout, Margin, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::services::sync::Operation;
use crate::workspace::TabKind;

pub fn panel(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    ui.horizontal(|ui| {
        ui.set_min_height(26.0);
        ui.add_space(4.0);
        ui.label(
            RichText::new("Controle de versão")
                .font(theme::medium(13.5))
                .color(palette.text_secondary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.sync.busy() {
                ui.add(egui::Spinner::new().size(13.0));
            } else if widgets::icon_button_ex(ui, icons::ARROW_CLOCKWISE, "Atualizar", 22.0, None).clicked() {
                app.load_sync_settings();
                app.refresh_git_status();
            }
        });
    });
    if !sooth_sync::Git::available() {
        widgets::empty_state(
            ui,
            icons::GIT_BRANCH,
            "git não encontrado",
            "Instale o git para sincronizar o cofre.",
        );
        return;
    }
    if !app.sync_ui.is_repo {
        not_a_repo(app, ui);
        return;
    }
    let busy = app.sync.busy();
    let status = app.sync_ui.status.clone().unwrap_or_default();
    Frame::new()
        .fill(palette.fill)
        .corner_radius(10)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::GIT_BRANCH)
                        .font(theme::regular(13.0))
                        .color(palette.text_secondary),
                );
                ui.label(
                    RichText::new(&status.branch)
                        .font(theme::semibold(12.5))
                        .color(palette.text),
                );
                if status.ahead > 0 {
                    widgets::chip(ui, &format!("↑{}", status.ahead), palette.accent, palette.accent_soft);
                }
                if status.behind > 0 {
                    widgets::chip(
                        ui,
                        &format!("↓{}", status.behind),
                        palette.blue,
                        palette.soft(palette.blue),
                    );
                }
            });
            let remote = status.remote_url.clone().unwrap_or_else(|| "sem remoto".into());
            ui.add(
                egui::Label::new(
                    RichText::new(remote)
                        .font(theme::regular(11.0))
                        .color(palette.text_tertiary),
                )
                .truncate(),
            );
            if let Some(at) = app.sync_ui.last_sync {
                ui.label(
                    RichText::new(format!("Última sincronização às {}", at.format("%H:%M")))
                        .font(theme::regular(11.0))
                        .color(palette.text_tertiary),
                );
            }
            if let Some(err) = &app.sync_ui.last_error {
                ui.add(egui::Label::new(RichText::new(err).font(theme::regular(11.0)).color(palette.orange)).wrap());
            }
        });
    ui.add_space(6.0);
    ui.add(
        TextEdit::multiline(&mut app.sync_ui.message)
            .hint_text(format!("Mensagem (padrão: {})", app.sync_ui.settings.commit_message))
            .desired_rows(2)
            .desired_width(ui.available_width())
            .font(theme::regular(12.5)),
    );
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let message = (!app.sync_ui.message.trim().is_empty()).then(|| app.sync_ui.message.clone());
        if widgets::Button::primary("Sincronizar")
            .icon(icons::ARROWS_CLOCKWISE)
            .small()
            .enabled(!busy)
            .show(ui)
            .on_hover_text("Commit, pull e push (Ctrl+Shift+S)")
            .clicked()
        {
            app.run_sync(Operation::Sync { message, auto: false });
        }
        if widgets::icon_button_ex(ui, icons::GIT_COMMIT, "Commit (Ctrl+Shift+M)", 24.0, None).clicked() && !busy {
            let message = (!app.sync_ui.message.trim().is_empty()).then(|| app.sync_ui.message.clone());
            app.run_sync(Operation::Commit { message });
        }
        if widgets::icon_button_ex(ui, icons::CLOUD_ARROW_DOWN, "Pull", 24.0, None).clicked() && !busy {
            app.run_sync(Operation::Pull);
        }
        if widgets::icon_button_ex(ui, icons::CLOUD_ARROW_UP, "Push (Ctrl+Shift+P)", 24.0, None).clicked() && !busy {
            app.run_sync(Operation::Push);
        }
    });
    ui.add_space(6.0);
    let mut open = None;
    let mut open_resolver = false;
    let mut discard = None;
    ScrollArea::vertical()
        .id_salt("git-changes")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !app.sync_ui.conflicts.is_empty() || status.in_progress.is_some() {
                Frame::new()
                    .fill(palette.orange_soft)
                    .corner_radius(16)
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icons::WARNING).font(theme::icon_fill(15.0)).color(palette.orange));
                            let title = if app.sync_ui.conflicts.is_empty() {
                                "Mescla pronta para concluir".to_string()
                            } else {
                                format!("{} arquivo(s) em conflito", app.sync_ui.conflicts.len())
                            };
                            ui.label(RichText::new(title).font(theme::semibold(13.0)).color(palette.text));
                        });
                        ui.label(
                            RichText::new("Os dois lados mudaram os mesmos arquivos. Compare as versões lado a lado e escolha o que fica.")
                                .font(theme::regular(12.0))
                                .color(palette.text_secondary),
                        );
                        ui.add_space(6.0);
                        let width = ui.available_width();
                        if widgets::Button::primary("Comparar e resolver")
                            .icon(icons::GIT_DIFF)
                            .min_width(width)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            open_resolver = true;
                        }
                    });
                ui.add_space(8.0);
            }
            ui.label(
                RichText::new(format!("Alterações  {}", status.changes.len()))
                    .font(theme::medium(13.0))
                    .color(palette.text_secondary),
            );
            if status.changes.is_empty() {
                ui.label(
                    RichText::new("Nada pendente.")
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
            }
            let git = app
                .vault
                .as_ref()
                .map(|v| sooth_sync::Git::new(&v.root, &app.sync_ui.settings, sooth_sync::Credentials::default()));
            let limit = 60usize;
            for change in status.changes.iter().filter(|c| !c.conflicted()).take(limit) {
                let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                if response.hovered() {
                    ui.painter().rect_filled(rect, 6, palette.fill);
                }
                let color = match change.label() {
                    "novo" | "adicionado" => palette.green,
                    "apagado" => palette.red,
                    "conflito" => palette.red,
                    _ => palette.orange,
                };
                let letter = match change.label() {
                    "novo" => "U",
                    "adicionado" => "A",
                    "apagado" => "D",
                    "renomeado" => "R",
                    "conflito" => "!",
                    _ => "M",
                };
                ui.painter().text(
                    pos2(rect.min.x + 10.0, rect.center().y),
                    Align2::CENTER_CENTER,
                    letter,
                    theme::mono_medium(11.0),
                    color,
                );
                let name = change.path.rsplit('/').next().unwrap_or(&change.path);
                let galley = widgets::truncated(
                    ui.painter(),
                    name,
                    theme::regular(12.5),
                    palette.text,
                    rect.width() - 30.0,
                );
                ui.painter().galley(
                    pos2(rect.min.x + 22.0, rect.center().y - galley.size().y / 2.0),
                    galley,
                    palette.text,
                );
                let response = response
                    .on_hover_text(&change.path)
                    .on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked()
                    && let Some(git) = &git
                {
                    open = Some(git.vault_path(&change.path));
                }
                egui::Popup::context_menu(&response).show(|ui| {
                    if widgets::menu_item(ui, icons::ARROW_COUNTER_CLOCKWISE, "Descartar alteração", true) {
                        discard = Some(change.clone());
                    }
                });
            }
            let hidden = status.changes.iter().filter(|c| !c.conflicted()).count().saturating_sub(limit);
            if hidden > 0 {
                ui.label(
                    RichText::new(format!("e mais {hidden} arquivo(s)"))
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
            }
        });
    if let Some(path) = open
        && app.vault.as_ref().is_some_and(|v| v.files.contains_key(&path))
    {
        app.open_path(&path, false);
    }
    if open_resolver {
        app.open_conflicts(None);
    }
    if let Some(change) = discard {
        app.run_sync(Operation::Discard(change));
    }
}

fn not_a_repo(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    ui.add_space(8.0);
    ui.label(
        RichText::new("Este cofre ainda não é um repositório git. Crie um e ligue a um repositório do GitHub para sincronizar como o plugin obsidian-git.")
            .font(theme::regular(12.5))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    ui.label(
        RichText::new("URL do remoto (opcional)")
            .font(theme::regular(11.5))
            .color(palette.text_tertiary),
    );
    widgets::text_field(
        ui,
        "git-remote",
        &mut app.sync_ui.remote_input,
        "git@github.com:voce/cofre.git",
        ui.available_width(),
    );
    ui.add_space(8.0);
    if widgets::Button::primary("Criar repositório")
        .icon(icons::GIT_BRANCH)
        .show(ui)
        .clicked()
    {
        let remote = app.sync_ui.remote_input.clone();
        app.run_sync(Operation::Init { remote });
    }
    if !app.sync_ui.settings.base_path.is_empty() {
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "O obsidian-git deste cofre usa a subpasta \"{}\" como repositório.",
                app.sync_ui.settings.base_path
            ))
            .font(theme::regular(11.5))
            .color(palette.orange),
        );
    }
}

pub fn history_tab(app: &mut App, ui: &mut Ui, index: usize) {
    let palette = Palette::of(ui.ctx());
    let Some(vault) = &app.vault else {
        return;
    };
    let git = sooth_sync::Git::new(&vault.root, &app.sync_ui.settings, sooth_sync::Credentials::default());
    let Some(TabKind::History {
        path,
        commits,
        selected,
        preview,
    }) = app.tabs.get_mut(index).map(|t| &mut t.kind)
    else {
        return;
    };
    let path = path.clone();
    let mut restore: Option<String> = None;
    crate::views::center::page_header(ui, &format!("Histórico de {}", sooth_vault::stem_of(&path)), &path);
    ui.add_space(8.0);
    let available = ui.available_rect_before_wrap();
    let list_rect = egui::Rect::from_min_size(
        available.min,
        vec2(320.0f32.min(available.width() * 0.4), available.height()),
    );
    let preview_rect = egui::Rect::from_min_max(pos2(list_rect.max.x + 12.0, available.min.y), available.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
        ScrollArea::vertical().id_salt("history-list").show(ui, |ui| {
            if commits.is_empty() {
                ui.label(RichText::new("Sem commits para este arquivo (ou carregando…)").color(palette.text_tertiary));
            }
            for (i, commit) in commits.iter().enumerate() {
                let is_selected = *selected == Some(i);
                let response = Frame::new()
                    .fill(if is_selected { palette.accent_soft } else { palette.fill })
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&commit.message)
                                .font(theme::medium(12.5))
                                .color(palette.text),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                &commit.date[..commit.date.len().min(16)],
                                &commit.hash[..8.min(commit.hash.len())]
                            ))
                            .font(theme::mono(10.5))
                            .color(palette.text_tertiary),
                        );
                    })
                    .response
                    .interact(Sense::click())
                    .on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked() {
                    *selected = Some(i);
                    *preview = git.repo_path(&path).and_then(|repo| git.show(&commit.hash, &repo).ok());
                }
                ui.add_space(4.0);
            }
        });
    });
    ui.scope_builder(egui::UiBuilder::new().max_rect(preview_rect), |ui| {
        if let Some(text) = preview.clone() {
            ui.horizontal(|ui| {
                if widgets::Button::new("Restaurar esta versão")
                    .icon(icons::ARROW_COUNTER_CLOCKWISE)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    restore = Some(text.clone());
                }
                if widgets::Button::new("Copiar")
                    .icon(icons::COPY)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    ui.ctx().copy_text(text.clone());
                }
            });
            ui.add_space(6.0);
            ScrollArea::vertical().id_salt("history-preview").show(ui, |ui| {
                crate::markdown::render::code_block(ui, "", &text, 14.0);
            });
        } else {
            widgets::empty_state(
                ui,
                icons::GIT_COMMIT,
                "Escolha uma versão",
                "Veja o conteúdo e restaure se quiser.",
            );
        }
    });
    ui.allocate_rect(available, Sense::hover());
    if let Some(text) = restore
        && let Some(vault) = &mut app.vault
    {
        match vault.write_text(&path, &text) {
            Ok(()) => {
                for tab in &mut app.tabs {
                    if let TabKind::Note(note) = &mut tab.kind
                        && note.path == path
                    {
                        note.reload(text.clone(), None);
                    }
                }
                app.notify("Versão restaurada (sincronize para registrar)");
            }
            Err(err) => app.error(err.to_string()),
        }
    }
}
