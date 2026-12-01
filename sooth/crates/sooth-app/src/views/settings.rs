use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::commands;
use crate::services::plugin_install::{self, Installed};
use crate::services::storage::{self, Part, Slice, Usage};
use crate::views::recordings::size_label;

const DISK_REFRESH: std::time::Duration = std::time::Duration::from_secs(60);
use crate::views::center::page_header;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Section {
    #[default]
    General,
    Files,
    Daily,
    Audio,
    Sync,
    Plugins,
    Mcp,
    Keys,
}

#[derive(Default)]
pub struct SettingsUi {
    pub section: Section,
    pub plugin_dir_input: String,
    pub show_token: bool,
    pub plugin_source: String,
    pub install: Option<InstallJob>,
    disk: Option<Usage>,
    disk_requested: Option<std::time::Instant>,
    disk_loading: Option<std::sync::mpsc::Receiver<Usage>>,
}

pub struct InstallJob {
    events: std::sync::mpsc::Receiver<plugin_install::Event>,
    log: Vec<String>,
    result: Option<Result<Vec<plugin_install::Installed>, String>>,
    show_log: bool,
}

fn start_install(app: &mut App, sources: Vec<String>) {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("plugin-install".into())
        .spawn(move || plugin_install::install(sources, tx))
        .ok();
    app.settings_ui.install = Some(InstallJob {
        events: rx,
        log: Vec::new(),
        result: None,
        show_log: false,
    });
}

fn install_section(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    let mut finished = None;
    if let Some(job) = app.settings_ui.install.as_mut() {
        while let Ok(event) = job.events.try_recv() {
            match event {
                plugin_install::Event::Log(line) => {
                    job.log.push(line);
                    if job.log.len() > 400 {
                        job.log.drain(..100);
                    }
                }
                plugin_install::Event::Done(result) => {
                    finished = Some(result.clone());
                    job.result = Some(result);
                }
            }
        }
        if job.result.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
    if let Some(Ok(done)) = finished {
        let loaded: Vec<String> = app
            .plugins
            .plugins
            .iter()
            .map(|p| {
                p.path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            })
            .collect();
        let replaced = done.iter().any(|d| loaded.contains(&d.file));
        commands::run(app, &ctx, "rescan-plugins");
        if replaced {
            app.notify("Plugin atualizado: reinicie o sooth para usar a versão nova");
        }
    }
    let running = app.settings_ui.install.as_ref().is_some_and(|j| j.result.is_none());
    widgets::section_title(ui, "Instalar plugin");
    group(ui, |ui| {
        ui.label(
            RichText::new("Repositório do GitHub (usuario/repo ou URL) ou pasta local com o código do plugin. O sooth compila o plugin junto com o próprio código, com a mesma versão do Rust, para ele ser compatível.")
                .font(theme::regular(12.0))
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let response = widgets::text_field(
                ui,
                "plugin-source",
                &mut app.settings_ui.plugin_source,
                "usuario/repo ou ~/codigo/meu-plugin",
                340.0,
            );
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let source = app.settings_ui.plugin_source.trim().to_string();
            let clicked = widgets::Button::primary("Instalar")
                .icon(icons::DOWNLOAD_SIMPLE)
                .small()
                .enabled(!running && !source.is_empty())
                .show(ui)
                .clicked();
            if (clicked || enter) && !running && !source.is_empty() {
                start_install(app, vec![source]);
            }
            if widgets::Button::new("Escolher pasta")
                .icon(icons::FOLDER_OPEN)
                .small()
                .enabled(!running)
                .show(ui)
                .clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                app.settings_ui.plugin_source = dir.display().to_string();
            }
        });
        if let Some(job) = app.settings_ui.install.as_mut() {
            ui.add_space(8.0);
            ui.horizontal(|ui| match &job.result {
                None => {
                    ui.add(egui::Spinner::new().size(14.0));
                    let last = job.log.last().cloned().unwrap_or_else(|| "preparando".into());
                    ui.add(
                        egui::Label::new(
                            RichText::new(last)
                                .font(theme::mono(11.5))
                                .color(palette.text_secondary),
                        )
                        .truncate(),
                    );
                }
                Some(Ok(done)) => {
                    let names: Vec<&str> = done.iter().map(|d| d.package.as_str()).collect();
                    ui.label(
                        RichText::new(format!("{} Instalado: {}", icons::CHECK_CIRCLE, names.join(", ")))
                            .font(theme::medium(12.5))
                            .color(palette.green),
                    );
                }
                Some(Err(err)) => {
                    ui.add(egui::Label::new(RichText::new(err).font(theme::regular(12.0)).color(palette.red)).wrap());
                }
            });
            ui.horizontal(|ui| {
                let label = if job.show_log {
                    "Esconder detalhes"
                } else {
                    "Ver detalhes"
                };
                if widgets::Button::plain(label).small().show(ui).clicked() {
                    job.show_log = !job.show_log;
                }
            });
            if job.show_log {
                Frame::new()
                    .fill(palette.well)
                    .corner_radius(8)
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ScrollArea::vertical()
                            .id_salt("plugin-install-log")
                            .max_height(220.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for line in &job.log {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(line)
                                                .font(theme::mono(11.0))
                                                .color(palette.text_secondary),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    });
            }
        }
        let installed = plugin_install::registry();
        if !installed.is_empty() {
            ui.add_space(8.0);
            widgets::separator(ui);
            let stale: Vec<String> = installed
                .iter()
                .filter(|e| plugin_install::is_stale(e))
                .map(|e| e.source.clone())
                .collect();
            let mut action: Option<(bool, Installed)> = None;
            for entry in &installed {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&entry.package)
                            .font(theme::semibold(12.5))
                            .color(palette.text),
                    );
                    if let Some(revision) = &entry.revision {
                        ui.label(
                            RichText::new(revision)
                                .font(theme::mono(10.5))
                                .color(palette.text_tertiary),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::Button::new("Remover")
                            .small()
                            .enabled(!running)
                            .show(ui)
                            .clicked()
                        {
                            action = Some((false, entry.clone()));
                        }
                        if widgets::Button::new("Atualizar")
                            .icon(icons::ARROWS_CLOCKWISE)
                            .small()
                            .enabled(!running)
                            .show(ui)
                            .clicked()
                        {
                            action = Some((true, entry.clone()));
                        }
                    });
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(&entry.source)
                            .font(theme::mono(10.5))
                            .color(palette.text_tertiary),
                    )
                    .truncate(),
                )
                .on_hover_text(&entry.source);
                if plugin_install::is_stale(entry) {
                    ui.label(
                        RichText::new(format!(
                            "compilado para o sooth {}; recompile para esta versão",
                            entry.built_for
                        ))
                        .font(theme::regular(11.5))
                        .color(palette.orange),
                    );
                }
            }
            if !stale.is_empty() {
                ui.add_space(4.0);
                if widgets::Button::new("Recompilar todos para esta versão")
                    .small()
                    .enabled(!running)
                    .show(ui)
                    .clicked()
                {
                    let mut sources = stale;
                    sources.dedup();
                    start_install(app, sources);
                }
            }
            match action {
                Some((true, entry)) => start_install(app, vec![entry.source]),
                Some((false, entry)) => match plugin_install::remove(&entry.package) {
                    Ok(()) => app.notify(format!("{} removido; reinicie o sooth para descarregar", entry.package)),
                    Err(err) => app.error(err),
                },
                None => {}
            }
        }
    });
}

fn row(ui: &mut Ui, title: &str, detail: &str, control: impl FnOnce(&mut Ui)) {
    widgets::form_row(ui, title, detail, control);
}

fn group(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    widgets::group(ui, add);
    ui.add_space(14.0);
}

fn combo(ui: &mut Ui, id: &str, value: &mut String, options: &[(&str, &str)]) -> bool {
    let current = options
        .iter()
        .find(|(v, _)| *v == value.as_str())
        .map(|(_, l)| l.to_string())
        .unwrap_or_else(|| value.clone());
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .width(200.0)
        .show_ui(ui, |ui| {
            for (option, label) in options {
                if ui.selectable_label(value.as_str() == *option, *label).clicked() {
                    *value = option.to_string();
                    changed = true;
                }
            }
        });
    changed
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    page_header(ui, "Ajustes", "Preferências do app, do cofre e dos plugins.");
    ui.add_space(10.0);
    let mut section = app.settings_ui.section;
    widgets::segmented(
        ui,
        "settings-section",
        &mut section,
        &[
            (Section::General, "Geral"),
            (Section::Files, "Arquivos e links"),
            (Section::Daily, "Diário e modelos"),
            (Section::Audio, "Áudio"),
            (Section::Sync, "Sincronização"),
            (Section::Plugins, "Plugins"),
            (Section::Mcp, "Assistente"),
            (Section::Keys, "Atalhos"),
        ],
    );
    app.settings_ui.section = section;
    ui.add_space(12.0);
    ScrollArea::vertical()
        .id_salt("settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width((ui.available_width() - 14.0).min(780.0));
            match section {
                Section::General => general(app, ui, &ctx),
                Section::Files => files(app, ui),
                Section::Daily => daily(app, ui),
                Section::Audio => audio(app, ui),
                Section::Sync => sync(app, ui),
                Section::Plugins => plugins(app, ui),
                Section::Mcp => mcp(app, ui),
                Section::Keys => keys(app, ui),
            }
        });
}

fn general(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    widgets::section_title(ui, "Aparência");
    group(ui, |ui| {
        row(ui, "Tema", "Segue o sistema por padrão", |ui| {
            let mut theme_choice = app.settings.theme.clone();
            if combo(
                ui,
                "theme",
                &mut theme_choice,
                &[("system", "Sistema"), ("light", "Claro"), ("dark", "Escuro")],
            ) {
                app.set_theme(ctx, &theme_choice);
            }
        });
        widgets::separator(ui);
        row(ui, "Tamanho da fonte", "Ctrl+= e Ctrl+- também ajustam", |ui| {
            let mut size = app.settings.editor_font_size;
            if ui.add(egui::Slider::new(&mut size, 11.0..=24.0).step_by(0.5)).changed() {
                app.settings.editor_font_size = size;
                app.save_settings();
            }
        });
        widgets::separator(ui);
        row(
            ui,
            "Largura de leitura",
            "Limita o texto a uma coluna confortável nos modos Editar e Ler",
            |ui| {
                if widgets::toggle(ui, &mut app.settings.readable_width).changed() {
                    app.save_settings();
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            "Rolagem sincronizada no Dividir",
            "Rolar o editor ou a prévia leva o outro lado ao mesmo trecho",
            |ui| {
                if widgets::toggle(ui, &mut app.settings.split_sync).changed() {
                    app.save_settings();
                }
            },
        );
        widgets::separator(ui);
        row(ui, "Modo padrão ao abrir notas", "", |ui| {
            let mut mode = app.settings.default_mode.clone();
            if combo(
                ui,
                "default-mode",
                &mut mode,
                &[("source", "Edição"), ("reading", "Leitura"), ("split", "Dividido")],
            ) {
                app.settings.default_mode = mode;
                app.save_settings();
            }
        });
    });
    widgets::section_title(ui, "Janela");
    group(ui, |ui| {
        row(
            ui,
            "Manter na bandeja ao fechar",
            "A gravação automática continua com a janela fechada",
            |ui| {
                if widgets::toggle(ui, &mut app.settings.keep_in_tray).changed() {
                    app.save_settings();
                }
            },
        );
        if crate::services::autostart::supported() {
            widgets::separator(ui);
            let mut autostart = crate::services::autostart::enabled();
            row(
                ui,
                "Abrir ao iniciar o computador",
                "Para a gravação automática de reuniões já estar ligada depois do login",
                |ui| {
                    if widgets::toggle(ui, &mut autostart).changed()
                        && let Err(err) = crate::services::autostart::set(autostart)
                    {
                        app.error(format!("Não foi possível mudar a inicialização: {err}"));
                    }
                },
            );
        }
    });
    widgets::section_title(ui, "Cofre");
    group(ui, |ui| {
        let root = app
            .vault
            .as_ref()
            .map(|v| v.root.to_string_lossy().to_string())
            .unwrap_or_default();
        row(ui, "Pasta do cofre", &root, |ui| {
            if widgets::Button::new("Abrir")
                .icon(icons::FOLDER_OPEN)
                .small()
                .show(ui)
                .clicked()
            {
                commands::run(app, ctx, "open-vault-folder");
            }
            if widgets::Button::new("Trocar").small().show(ui).clicked() {
                commands::run(app, ctx, "switch-vault");
            }
        });
    });
    disk_usage(app, ui);
}

fn save_app_key(app: &mut App, key: &str, value: serde_json::Value) {
    let Some(vault) = &mut app.vault else {
        return;
    };
    if let Err(err) = sooth_vault::config::save_app_key(&vault.root, key, value) {
        app.error(err.to_string());
        return;
    }
    vault.reload_config();
}

fn files(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let Some(vault) = &app.vault else {
        return;
    };
    let mut config = vault.app.clone();
    ui.label(
        RichText::new("Estas opções ficam em .obsidian/app.json, as mesmas do Obsidian.")
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    let mut changes: Vec<(&str, serde_json::Value)> = Vec::new();
    group(ui, |ui| {
        row(ui, "Local de novas notas", "", |ui| {
            if combo(
                ui,
                "new-location",
                &mut config.new_file_location,
                &[
                    ("root", "Raiz do cofre"),
                    ("current", "Mesma pasta da nota atual"),
                    ("folder", "Pasta específica"),
                ],
            ) {
                changes.push(("newFileLocation", config.new_file_location.clone().into()));
            }
        });
        if config.new_file_location == "folder" {
            widgets::separator(ui);
            row(ui, "Pasta para novas notas", "", |ui| {
                if widgets::text_field(ui, "new-folder-path", &mut config.new_file_folder, "Notas", 220.0).lost_focus()
                {
                    changes.push(("newFileFolderPath", config.new_file_folder.clone().into()));
                }
            });
        }
        widgets::separator(ui);
        row(
            ui,
            "Pasta de anexos",
            "\"/\" = raiz, \"./\" = pasta da nota, \"./Assets\" = subpasta da nota",
            |ui| {
                if widgets::text_field(ui, "attachments", &mut config.attachment_folder, "/", 220.0).lost_focus() {
                    changes.push(("attachmentFolderPath", config.attachment_folder.clone().into()));
                }
            },
        );
    });
    group(ui, |ui| {
        row(ui, "Formato dos novos links", "", |ui| {
            if combo(
                ui,
                "link-format",
                &mut config.new_link_format,
                &[
                    ("shortest", "Caminho mais curto"),
                    ("relative", "Relativo à nota"),
                    ("absolute", "Absoluto no cofre"),
                ],
            ) {
                changes.push(("newLinkFormat", config.new_link_format.clone().into()));
            }
        });
        widgets::separator(ui);
        row(
            ui,
            "Usar [[wikilinks]]",
            "Desligado gera links markdown [nome](caminho.md)",
            |ui| {
                let mut wiki = !config.use_markdown_links;
                if widgets::toggle(ui, &mut wiki).changed() {
                    changes.push(("useMarkdownLinks", (!wiki).into()));
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            "Atualizar links ao renomear",
            "Reescreve os links em todas as notas",
            |ui| {
                if widgets::toggle(ui, &mut config.always_update_links).changed() {
                    changes.push(("alwaysUpdateLinks", config.always_update_links.into()));
                }
            },
        );
    });
    for (key, value) in changes {
        save_app_key(app, key, value);
    }
}

fn daily(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let Some(vault) = &app.vault else {
        return;
    };
    let mut daily = vault.daily.clone();
    let mut templates = vault.templates.clone();
    let mut save_daily = false;
    let mut organize = false;
    let mut save_templates = false;
    ui.label(
        RichText::new("Compatível com os plugins nativos \"Notas diárias\" e \"Modelos\" do Obsidian.")
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    widgets::section_title(ui, "Notas diárias");
    group(ui, |ui| {
        let preview = sooth_vault::moment::format(sooth_vault::moment::now(), &daily.format);
        row(ui, "Formato do nome", &format!("Hoje: {preview}"), |ui| {
            save_daily |= widgets::text_field(ui, "daily-format", &mut daily.format, "YYYY-MM-DD", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(ui, "Pasta", "", |ui| {
            save_daily |= widgets::text_field(ui, "daily-folder", &mut daily.folder, "Diário", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(ui, "Modelo", "Caminho de uma nota usada como modelo", |ui| {
            save_daily |=
                widgets::text_field(ui, "daily-template", &mut daily.template, "Modelos/Diário", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(
            ui,
            "Organizar notas antigas",
            "Move notas do dia soltas e reuniões para as pastas por data, atualizando os links",
            |ui| {
                if widgets::Button::new("Organizar…").small().show(ui).clicked() {
                    organize = true;
                }
            },
        );
    });
    widgets::section_title(ui, "Modelos");
    group(ui, |ui| {
        row(ui, "Pasta de modelos", "Alt+T insere um modelo na nota", |ui| {
            save_templates |=
                widgets::text_field(ui, "templates-folder", &mut templates.folder, "Modelos", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(ui, "Formato de {{date}}", "", |ui| {
            save_templates |=
                widgets::text_field(ui, "templates-date", &mut templates.date_format, "YYYY-MM-DD", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(ui, "Formato de {{time}}", "", |ui| {
            save_templates |=
                widgets::text_field(ui, "templates-time", &mut templates.time_format, "HH:mm", 220.0).lost_focus();
        });
    });
    let Some(vault) = &mut app.vault else {
        return;
    };
    if save_daily && let Err(err) = sooth_vault::config::save_daily(&vault.root, &daily) {
        app.error(err.to_string());
        return;
    }
    if save_templates && let Err(err) = sooth_vault::config::save_templates(&vault.root, &templates) {
        app.error(err.to_string());
        return;
    }
    if save_daily || save_templates {
        vault.reload_config();
    }
    if organize {
        app.ask_organize_dated_notes();
    }
}

fn plural(count: u64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn part_label(part: Part) -> &'static str {
    match part {
        Part::Audio => "Áudio das gravações",
        Part::ImportedAudio => "Áudio importado da aplicação legada",
        Part::Screens => "Telas capturadas",
        Part::Transcripts => "Transcrições",
        Part::Trash => "Gravações apagadas",
        Part::Vault => "Cofre",
        Part::Cache => "Cache",
        Part::Other => "Outros",
    }
}

fn part_detail(part: Part, slice: Slice) -> String {
    match part {
        Part::Audio => plural(slice.items, "gravação", "gravações"),
        Part::ImportedAudio => format!(
            "{} que continuam na pasta da aplicação legada",
            plural(slice.items, "arquivo", "arquivos")
        ),
        Part::Screens => plural(slice.items, "imagem", "imagens"),
        Part::Transcripts => plural(slice.items, "texto", "textos"),
        Part::Trash => format!(
            "{} na lixeira das gravações",
            plural(slice.items, "gravação", "gravações")
        ),
        Part::Vault => format!("{}: notas e anexos", plural(slice.items, "arquivo", "arquivos")),
        Part::Cache => "Formas de onda e compilação de plugins, refeitos quando preciso".into(),
        Part::Other => "Plugins, ajustes, dados das gravações e o restante".into(),
    }
}

fn part_color(part: Part, palette: &Palette) -> Color32 {
    match part {
        Part::Audio => palette.accent,
        Part::ImportedAudio => palette.purple,
        Part::Screens => palette.orange,
        Part::Transcripts => palette.green,
        Part::Trash => palette.red,
        Part::Vault => palette.blue,
        Part::Cache => palette.text_tertiary,
        Part::Other => palette.fill_strong,
    }
}

fn visible_parts(usage: &Usage) -> Vec<(Part, Slice)> {
    Part::ALL
        .into_iter()
        .map(|part| (part, usage.slice(part)))
        .filter(|(part, slice)| {
            slice.bytes > 0 || matches!(part, Part::Audio | Part::Screens | Part::Transcripts | Part::Vault)
        })
        .collect()
}

fn usage_bar(ui: &mut Ui, usage: &Usage, palette: &Palette) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 5, palette.fill_strong);
    let total = usage.total();
    if total == 0 {
        return;
    }
    let filled: Vec<(Part, Slice)> = visible_parts(usage)
        .into_iter()
        .filter(|(_, slice)| slice.bytes > 0)
        .collect();
    let mut left = rect.min.x;
    let mut hovered = None;
    for (index, (part, slice)) in filled.iter().enumerate() {
        let width = (rect.width() * slice.bytes as f32 / total as f32).max(3.0);
        let last = index + 1 == filled.len();
        let right = if last {
            rect.max.x
        } else {
            (left + width).min(rect.max.x)
        };
        let segment = Rect::from_min_max(pos2(left, rect.min.y), pos2(right, rect.max.y));
        let corners = CornerRadius {
            nw: if index == 0 { 5 } else { 0 },
            sw: if index == 0 { 5 } else { 0 },
            ne: if last { 5 } else { 0 },
            se: if last { 5 } else { 0 },
        };
        painter.rect_filled(segment, corners, part_color(*part, palette));
        if !last {
            painter.vline(right, rect.y_range(), Stroke::new(1.5, palette.glass_surface));
        }
        if response.hover_pos().is_some_and(|pos| segment.contains(pos)) {
            hovered = Some((*part, *slice));
        }
        left = right;
    }
    if let Some((part, slice)) = hovered {
        response.on_hover_text_at_pointer(format!("{} · {}", part_label(part), size_label(slice.bytes)));
    }
}

fn part_row(ui: &mut Ui, part: Part, slice: Slice, total: u64, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.set_min_height(40.0);
        widgets::dot(ui, part_color(part, palette), 4.5);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.add_space(5.0);
            ui.label(
                RichText::new(part_label(part))
                    .font(theme::regular(13.5))
                    .color(palette.text),
            );
            ui.label(
                RichText::new(part_detail(part, slice))
                    .font(theme::regular(11.5))
                    .color(palette.text_secondary),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let share = if total == 0 {
                0.0
            } else {
                slice.bytes as f64 * 100.0 / total as f64
            };
            let share = if slice.bytes > 0 && share < 0.5 {
                "<1%".to_string()
            } else {
                format!("{share:.0}%")
            };
            ui.add_sized(
                vec2(44.0, 18.0),
                egui::Label::new(
                    RichText::new(share)
                        .font(theme::mono(11.5))
                        .color(palette.text_secondary),
                ),
            );
            ui.label(
                RichText::new(size_label(slice.bytes))
                    .font(theme::mono_medium(12.5))
                    .color(palette.text),
            );
        });
    });
}

fn request_disk_usage(app: &mut App, ctx: &egui::Context) {
    let vault = app.vault.as_ref().map(|vault| Slice {
        bytes: vault.files.values().map(|f| f.size).sum(),
        items: vault.files.len() as u64,
    });
    let (sender, receiver) = std::sync::mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let recordings = sooth_recordings::root();
        let imported_audio = sooth_recordings::list()
            .iter()
            .flat_map(|session| session.audio_paths())
            .filter(|path| !path.starts_with(&recordings))
            .collect();
        let usage = storage::measure(&storage::Locations {
            data_dir: crate::settings::data_dir(),
            recordings,
            cache: crate::settings::cache_dir(),
            vault,
            imported_audio,
        });
        let _ = sender.send(usage);
        ctx.request_repaint();
    });
    app.settings_ui.disk_loading = Some(receiver);
    app.settings_ui.disk_requested = Some(std::time::Instant::now());
}

fn disk_usage(app: &mut App, ui: &mut Ui) {
    if let Some(usage) = app.settings_ui.disk_loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
        app.settings_ui.disk = Some(usage);
        app.settings_ui.disk_loading = None;
    }
    let stale = app
        .settings_ui
        .disk_requested
        .is_none_or(|at| at.elapsed() >= DISK_REFRESH);
    if stale && app.settings_ui.disk_loading.is_none() {
        request_disk_usage(app, ui.ctx());
    }
    widgets::section_title(ui, "Uso de disco");
    let palette = Palette::of(ui.ctx());
    let mut refresh = false;
    group(ui, |ui| {
        let Some(usage) = app.settings_ui.disk.clone() else {
            row(ui, "Calculando…", "", |ui| {
                ui.add(egui::Spinner::new().size(14.0));
            });
            return;
        };
        let total = usage.total();
        let detail = match usage.free {
            Some(free) => format!(
                "Tudo o que o sooth guarda neste computador, com o cofre · {} livres no disco",
                size_label(free)
            ),
            None => "Tudo o que o sooth guarda neste computador, com o cofre".into(),
        };
        row(ui, &format!("{} no total", size_label(total)), &detail, |ui| {
            if widgets::icon_button(ui, icons::ARROW_CLOCKWISE, "Atualizar").clicked() {
                refresh = true;
            }
            if widgets::Button::new("Abrir pasta")
                .icon(icons::FOLDER_OPEN)
                .small()
                .show(ui)
                .clicked()
            {
                crate::media::open_external(&crate::settings::data_dir());
            }
            if app.settings_ui.disk_loading.is_some() {
                ui.add(egui::Spinner::new().size(14.0));
            }
        });
        ui.add_space(4.0);
        usage_bar(ui, &usage, &palette);
        ui.add_space(8.0);
        for (part, slice) in visible_parts(&usage) {
            widgets::separator(ui);
            part_row(ui, part, slice, total, &palette);
        }
    });
    if refresh && app.settings_ui.disk_loading.is_none() {
        request_disk_usage(app, ui.ctx());
    }
}

fn audio(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let mut import = false;
    let mut audio = app.settings.audio.clone();
    widgets::section_title(ui, "Gravação");
    group(ui, |ui| {
        row(
            ui,
            "Gravação automática",
            "Grava quando outro app usa o microfone (reuniões) e cria uma nota de reunião",
            |ui| {
                widgets::toggle(ui, &mut audio.auto_record);
            },
        );
        widgets::separator(ui);
        let platform = sooth_screen::platform();
        let capture_hint = match platform {
            sooth_screen::Platform::Portal => {
                "Wayland: na primeira vez o sistema pergunta quais telas compartilhar e lembra a escolha"
            }
            sooth_screen::Platform::PortalUnavailable => {
                sooth_screen::portal_problem().unwrap_or("Captura de tela no Wayland precisa da libpipewire-0.3")
            }
            sooth_screen::Platform::X11 => "X11: captura todos os monitores",
            sooth_screen::Platform::Gdi => "Windows: captura todos os monitores",
            sooth_screen::Platform::Unsupported => "Captura de tela indisponível nesta sessão",
        };
        row(
            ui,
            "Capturar a tela nas reuniões",
            "Durante gravações automáticas, salva a tela quando ela muda (fora do cofre)",
            |ui| {
                widgets::toggle(ui, &mut audio.screen_auto);
            },
        );
        widgets::separator(ui);
        row(ui, "Capturar a tela nas gravações manuais", capture_hint, |ui| {
            widgets::toggle(ui, &mut audio.screen_manual);
        });
        if let Some(err) = app.recording.auto_detect_error.lock().ok().and_then(|e| e.clone()) {
            ui.label(
                RichText::new(format!("Detecção indisponível: {err}"))
                    .font(theme::regular(11.5))
                    .color(palette.orange),
            );
        }
        widgets::separator(ui);
        row(
            ui,
            "Duração mínima (automática)",
            "Gravações automáticas mais curtas são descartadas",
            |ui| {
                let mut seconds = audio.min_seconds as f32;
                if ui
                    .add(egui::Slider::new(&mut seconds, 0.0..=300.0).suffix(" s"))
                    .changed()
                {
                    audio.min_seconds = seconds as i64;
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            "Áudio do sistema",
            "Separado em canais (microfone à esquerda) ou mixado",
            |ui| {
                combo(
                    ui,
                    "mix-mode",
                    &mut audio.mix_mode,
                    &[("stereo_split", "Canais separados"), ("mono_sum", "Mixado (mono)")],
                );
            },
        );
        widgets::separator(ui);
        let recordings_root = sooth_recordings::root().display().to_string();
        row(
            ui,
            "Pasta das gravações",
            &format!("Áudio e telas ficam fora do cofre, só neste computador: {recordings_root}"),
            |ui| {
                if widgets::Button::new("Abrir")
                    .icon(icons::FOLDER_OPEN)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    let root = sooth_recordings::root();
                    let _ = std::fs::create_dir_all(&root);
                    crate::media::open_external(&root);
                }
            },
        );
        widgets::separator(ui);
        row(ui, "Pasta das notas de reunião", "", |ui| {
            widgets::text_field(ui, "meetings-folder", &mut audio.meetings_folder, "Reuniões", 220.0);
        });
        widgets::separator(ui);
        row(
            ui,
            "Importar da aplicação legada",
            "Traz as gravações, transcrições, telas, cards e o tempo de cada card",
            |ui| {
                if widgets::Button::new("Importar…")
                    .icon(icons::DOWNLOAD_SIMPLE)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    import = true;
                }
            },
        );
    });
    widgets::section_title(ui, "Transcrição");
    group(ui, |ui| {
        row(ui, "Transcrever automaticamente", "Ao terminar cada gravação", |ui| {
            widgets::toggle(ui, &mut audio.auto_transcribe);
        });
        widgets::separator(ui);
        row(
            ui,
            "Onde transcrever",
            "Servidor (sooth-asr-server) ou modelo local via llama.cpp",
            |ui| {
                combo(
                    ui,
                    "stt-mode",
                    &mut audio.stt_mode,
                    &[("remote", "Servidor"), ("local", "Local")],
                );
            },
        );
        widgets::separator(ui);
        if audio.stt_mode == "remote" {
            row(ui, "URL do servidor", "", |ui| {
                widgets::text_field(ui, "stt-url", &mut audio.stt_url, "http://127.0.0.1:8765", 260.0);
            });
        } else {
            row(ui, "Modelo", "Baixado pelo llama-server no primeiro uso", |ui| {
                combo(
                    ui,
                    "stt-model",
                    &mut audio.local_model,
                    &[
                        (sooth_transcribe::local::DEFAULT_MODEL, "Qwen3-ASR 1.7B"),
                        (sooth_transcribe::local::SMALL_MODEL, "Qwen3-ASR 0.6B"),
                    ],
                );
            });
            widgets::separator(ui);
            row(ui, "llama-server", "Vazio procura no PATH", |ui| {
                widgets::text_field(ui, "llama-bin", &mut audio.llama_bin, "/usr/bin/llama-server", 260.0);
            });
        }
        widgets::separator(ui);
        row(ui, "Idioma", "Código como pt, en; vazio detecta", |ui| {
            widgets::text_field(ui, "stt-lang", &mut audio.stt_language, "pt", 120.0);
        });
    });
    if audio != app.settings.audio {
        app.settings.audio = audio;
        app.save_settings();
        app.update_destination();
    }
    if import {
        crate::views::import::open(app);
    }
}

fn sync(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let source = match app.sync_ui.source {
        Some(sooth_sync::SettingsSource::Sooth) => "Configuração própria do sooth (.sooth/sync.json).",
        Some(sooth_sync::SettingsSource::ObsidianGit) => "Usando as configurações do plugin obsidian-git deste cofre.",
        _ => "Valores padrão do obsidian-git.",
    };
    ui.label(
        RichText::new(source)
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    let mut settings = app.sync_ui.settings.clone();
    widgets::section_title(ui, "Automático");
    group(ui, |ui| {
        row(
            ui,
            "Sincronizar a cada (min)",
            "Commit, pull e push. 0 desliga (autoSaveInterval)",
            |ui| {
                ui.add(
                    egui::DragValue::new(&mut settings.auto_save_interval)
                        .range(0.0..=1440.0)
                        .speed(1.0),
                );
            },
        );
        widgets::separator(ui);
        row(
            ui,
            "Contar a partir da última edição",
            "autoBackupAfterFileChange",
            |ui| {
                widgets::toggle(ui, &mut settings.auto_backup_after_file_change);
            },
        );
        widgets::separator(ui);
        row(ui, "Pull a cada (min)", "0 desliga (autoPullInterval)", |ui| {
            ui.add(
                egui::DragValue::new(&mut settings.auto_pull_interval)
                    .range(0.0..=1440.0)
                    .speed(1.0),
            );
        });
        widgets::separator(ui);
        row(ui, "Pull ao abrir o cofre", "", |ui| {
            widgets::toggle(ui, &mut settings.auto_pull_on_boot);
        });
    });
    widgets::section_title(ui, "Commits");
    group(ui, |ui| {
        row(
            ui,
            "Mensagem",
            "{{date}}, {{hostname}}, {{numFiles}}, {{files}}",
            |ui| {
                widgets::text_field(
                    ui,
                    "commit-msg",
                    &mut settings.commit_message,
                    "vault backup: {{date}}",
                    260.0,
                );
            },
        );
        widgets::separator(ui);
        row(ui, "Mensagem automática", "", |ui| {
            widgets::text_field(
                ui,
                "auto-commit-msg",
                &mut settings.auto_commit_message,
                "vault backup: {{date}}",
                260.0,
            );
        });
        widgets::separator(ui);
        row(ui, "Formato da data", "", |ui| {
            widgets::text_field(
                ui,
                "commit-date",
                &mut settings.commit_date_format,
                "YYYY-MM-DD HH:mm:ss",
                260.0,
            );
        });
        widgets::separator(ui);
        row(ui, "Listar arquivos no corpo", "", |ui| {
            widgets::toggle(ui, &mut settings.list_changed_files_in_message_body);
        });
    });
    widgets::section_title(ui, "Pull e push");
    group(ui, |ui| {
        row(ui, "Método de integração", "", |ui| {
            let mut method = match settings.sync_method {
                sooth_sync::SyncMethod::Merge => "merge".to_string(),
                sooth_sync::SyncMethod::Rebase => "rebase".to_string(),
                sooth_sync::SyncMethod::Reset => "reset".to_string(),
            };
            if combo(
                ui,
                "sync-method",
                &mut method,
                &[
                    ("merge", "Merge"),
                    ("rebase", "Rebase"),
                    ("reset", "Reset (sobrescreve local)"),
                ],
            ) {
                settings.sync_method = match method.as_str() {
                    "rebase" => sooth_sync::SyncMethod::Rebase,
                    "reset" => sooth_sync::SyncMethod::Reset,
                    _ => sooth_sync::SyncMethod::Merge,
                };
            }
        });
        widgets::separator(ui);
        row(ui, "Pull antes do push", "", |ui| {
            widgets::toggle(ui, &mut settings.pull_before_push);
        });
        widgets::separator(ui);
        row(ui, "Desativar push", "", |ui| {
            widgets::toggle(ui, &mut settings.disable_push);
        });
        widgets::separator(ui);
        row(
            ui,
            "Subpasta do repositório",
            "basePath do obsidian-git; vazio = raiz do cofre",
            |ui| {
                widgets::text_field(ui, "base-path", &mut settings.base_path, "", 220.0);
            },
        );
    });
    widgets::section_title(ui, "GitHub");
    group(ui, |ui| {
        row(ui, "Remoto (origin)", "", |ui| {
            if widgets::Button::new("Salvar").small().show(ui).clicked() {
                let url = app.sync_ui.remote_input.clone();
                app.run_sync(crate::services::sync::Operation::SetRemote(url));
            }
            widgets::text_field(
                ui,
                "remote-url",
                &mut app.sync_ui.remote_input,
                "git@github.com:voce/cofre.git",
                260.0,
            );
        });
        widgets::separator(ui);
        row(
            ui,
            "Token (HTTPS)",
            "Personal access token para repositórios privados via https://github.com. Fica só neste computador.",
            |ui| {
                if widgets::icon_button(
                    ui,
                    if app.settings_ui.show_token {
                        icons::EYE_SLASH
                    } else {
                        icons::EYE
                    },
                    "Mostrar",
                )
                .clicked()
                {
                    app.settings_ui.show_token = !app.settings_ui.show_token;
                }
                let response = if app.settings_ui.show_token {
                    widgets::text_field(ui, "gh-token", &mut app.settings.github_token, "ghp_…", 220.0)
                } else {
                    widgets::password_field(ui, "gh-token", &mut app.settings.github_token, "ghp_…", 220.0)
                };
                if response.lost_focus() {
                    app.save_settings();
                }
            },
        );
    });
    ui.horizontal(|ui| {
        if widgets::Button::new("Gravar também no obsidian-git")
            .small()
            .show(ui)
            .on_hover_text("Atualiza .obsidian/plugins/obsidian-git/data.json")
            .clicked()
            && let Some(vault) = &app.vault
        {
            match sooth_sync::write_obsidian_settings(&vault.root, &settings) {
                Ok(()) => app.notify("Configurações copiadas para o obsidian-git"),
                Err(err) => app.error(err.to_string()),
            }
        }
    });
    if settings != app.sync_ui.settings {
        let base_changed = settings.base_path != app.sync_ui.settings.base_path;
        app.sync_ui.settings = settings.clone();
        if let Some(vault) = &app.vault
            && let Err(err) = sooth_sync::save_settings(&vault.root, &settings)
        {
            app.error(err.to_string());
        }
        app.sync_ui.source = Some(sooth_sync::SettingsSource::Sooth);
        if base_changed {
            app.load_sync_settings();
        }
    }
}

fn plugins(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    install_section(app, ui);
    widgets::section_title(ui, "Pastas");
    ui.label(
        RichText::new("Plugins são bibliotecas Rust (.so/.dll) que implementam o contrato sooth-api. O sooth procura nestas pastas:")
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    for dir in app.settings.plugin_search_dirs() {
        ui.label(
            RichText::new(dir.to_string_lossy())
                .font(theme::mono(11.5))
                .color(palette.text_tertiary),
        );
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        widgets::text_field(
            ui,
            "plugin-dir",
            &mut app.settings_ui.plugin_dir_input,
            "/caminho/para/sooth-plugins/target/release",
            360.0,
        );
        if widgets::Button::new("Adicionar pasta").small().show(ui).clicked()
            && !app.settings_ui.plugin_dir_input.trim().is_empty()
        {
            let dir = app.settings_ui.plugin_dir_input.trim().to_string();
            app.settings.plugin_dirs.push(dir);
            app.settings_ui.plugin_dir_input.clear();
            app.save_settings();
            commands::run(app, &ui.ctx().clone(), "rescan-plugins");
        }
        if widgets::Button::new("Procurar de novo")
            .icon(icons::ARROW_CLOCKWISE)
            .small()
            .show(ui)
            .clicked()
        {
            commands::run(app, &ui.ctx().clone(), "rescan-plugins");
        }
    });
    ui.add_space(12.0);
    if app.plugins.plugins.is_empty() {
        widgets::empty_state(
            ui,
            icons::PUZZLE_PIECE,
            "Nenhum plugin carregado",
            "Compile sooth-plugins e aponte a pasta target/release.",
        );
    }
    let mut toggled: Option<(usize, bool)> = None;
    for index in 0..app.plugins.plugins.len() {
        let (manifest, enabled, has_settings, path) = {
            let entry = &app.plugins.plugins[index];
            (
                entry.manifest.clone(),
                entry.enabled,
                entry.has_settings,
                entry.path.clone(),
            )
        };
        Frame::new()
            .fill(palette.well)
            .corner_radius(12)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(icons::PUZZLE_PIECE)
                            .font(theme::regular(16.0))
                            .color(palette.accent),
                    );
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("{} {}", manifest.name, manifest.version))
                                .font(theme::semibold(13.5))
                                .color(palette.text),
                        );
                        ui.label(
                            RichText::new(&manifest.description)
                                .font(theme::regular(12.0))
                                .color(palette.text_secondary),
                        );
                        ui.label(
                            RichText::new(path.to_string_lossy())
                                .font(theme::mono(10.5))
                                .color(palette.text_tertiary),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut on = enabled;
                        if widgets::toggle(ui, &mut on).changed() {
                            toggled = Some((index, on));
                        }
                    });
                });
                if enabled && has_settings {
                    ui.add_space(6.0);
                    widgets::separator(ui);
                    ui.add_space(6.0);
                    app.with_plugin_context(|plugins, cx| {
                        plugins.with(index, cx, |plugin, host| plugin.settings_ui(ui, host))
                    });
                }
            });
        ui.add_space(8.0);
    }
    if !app.plugins.errors.is_empty() {
        widgets::section_title(ui, "Não carregados");
        for (path, error) in app.plugins.errors.clone() {
            ui.label(
                RichText::new(path.to_string_lossy())
                    .font(theme::mono(11.0))
                    .color(palette.text_secondary),
            );
            ui.label(RichText::new(error).font(theme::regular(11.5)).color(palette.orange));
            ui.add_space(4.0);
        }
    }
    if let Some((index, on)) = toggled {
        let id = app.plugins.plugins[index].manifest.id.clone();
        app.settings.disabled_plugins.retain(|d| d != &id);
        if !on {
            app.settings.disabled_plugins.push(id);
            app.with_plugin_context(|plugins, cx| plugins.with(index, cx, |plugin, host| plugin.unload(host)));
            app.plugins.plugins[index].loaded_for = None;
            app.plugins.plugins[index].enabled = false;
        } else {
            app.plugins.plugins[index].enabled = true;
            app.with_plugin_context(|plugins, cx| plugins.ensure_loaded(cx));
        }
        app.save_settings();
    }
}

fn mcp(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    ui.label(
        RichText::new("O sooth-mcp deixa um assistente (Claude, por exemplo) usar este cofre como a sua memória: buscar e ler notas, seguir links e menções, consultar tarefas, gravações e transcrições, criar notas e guardar lembretes na nota do dia. Também traz as ferramentas dos plugins e as conexões marcadas com \"Também pelo MCP do sooth\" em Conexões, então um Claude Code de fora só precisa conectar o sooth.")
            .font(theme::regular(12.5))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    let binary = crate::services::mcp_http::binary_path();
    let vault = app
        .vault
        .as_ref()
        .map(|v| v.root.to_string_lossy().to_string())
        .unwrap_or_default();
    let stdio = format!("claude mcp add sooth -- \"{}\" --vault \"{vault}\"", binary.display());
    widgets::section_title(ui, "Claude Code (stdio)");
    group(ui, |ui| {
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(&stdio).font(theme::mono(12.0)).color(palette.text)).wrap());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if widgets::Button::new("Copiar comando")
                .icon(icons::COPY)
                .small()
                .show(ui)
                .clicked()
            {
                ui.ctx().copy_text(stdio.clone());
            }
            if !binary.exists() {
                ui.label(
                    RichText::new("sooth-mcp não encontrado ao lado do app; rode make build")
                        .font(theme::regular(11.5))
                        .color(palette.orange),
                );
            }
        });
        ui.add_space(4.0);
    });
    widgets::section_title(ui, "Seu dia");
    let mut briefing = app.settings.briefing;
    group(ui, |ui| {
        row(
            ui,
            "Resumo do dia ao abrir",
            "Na primeira abertura do dia, o assistente escolhido (Claude Code ou Codex) lê notas, tarefas e conexões e mostra o que está previsto",
            |ui| {
                if widgets::toggle(ui, &mut briefing).changed() {
                    app.settings.briefing = briefing;
                    app.save_settings();
                }
            },
        );
    });
    widgets::section_title(ui, "HTTP");
    let mut enabled = app.settings.mcp_http;
    let mut changed = false;
    group(ui, |ui| {
        row(
            ui,
            "Servir via HTTP enquanto o app estiver aberto",
            "Para clientes que falam MCP por HTTP",
            |ui| {
                changed |= widgets::toggle(ui, &mut enabled).changed();
            },
        );
        widgets::separator(ui);
        row(ui, "Porta", "", |ui| {
            if widgets::text_field(ui, "mcp-port", &mut app.settings.mcp_port, "8976", 90.0).lost_focus() {
                changed = true;
            }
        });
        if enabled {
            let url = format!("http://127.0.0.1:{}/mcp", app.settings.mcp_port);
            widgets::separator(ui);
            row(ui, "Endereço", &url, |ui| {
                let running = app.mcp.running();
                ui.label(
                    RichText::new(if running { "ativo" } else { "parado" })
                        .font(theme::medium(12.0))
                        .color(if running { palette.green } else { palette.orange }),
                );
                if widgets::Button::new("Copiar").small().show(ui).clicked() {
                    ui.ctx()
                        .copy_text(format!("claude mcp add --transport http sooth {url}"));
                }
            });
        }
    });
    if changed {
        app.settings.mcp_http = enabled;
        app.save_settings();
        app.sync_mcp();
    }
}

fn keys(_app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    group(ui, |ui| {
        for builtin in commands::BUILTINS.iter().filter(|b| b.keys.is_some()) {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(
                    RichText::new(builtin.icon)
                        .font(theme::regular(13.0))
                        .color(palette.text_secondary),
                );
                ui.label(
                    RichText::new(builtin.name)
                        .font(theme::regular(13.0))
                        .color(palette.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(commands::shortcut_label(builtin.keys))
                            .font(theme::mono(12.0))
                            .color(palette.text_secondary),
                    );
                });
            });
        }
        for (label, keys) in [
            ("Negrito / itálico", "Ctrl+B / Ctrl+I"),
            ("Inserir link", "Ctrl+K"),
            ("Alternar tarefa", "Ctrl+Enter"),
            ("Seguir link no editor", "Ctrl+clique"),
            ("Abrir link em nova aba", "Ctrl+Shift+clique / botão do meio"),
            ("Ir para aba 1..9", "Ctrl+1..9"),
            ("Aba anterior", "Ctrl+Shift+Tab"),
        ] {
            ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.label(RichText::new(label).font(theme::regular(13.0)).color(palette.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(keys)
                            .font(theme::mono(12.0))
                            .color(palette.text_secondary),
                    );
                });
            });
        }
    });
}
