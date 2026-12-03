use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Rect, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::commands;
use crate::i18n::{t, tf, tn};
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
            app.notify(t("settings.plugins.updated_restart"));
        }
    }
    let running = app.settings_ui.install.as_ref().is_some_and(|j| j.result.is_none());
    widgets::section_title(ui, t("settings.plugins.install_title"));
    group(ui, |ui| {
        ui.label(
            RichText::new(t("settings.plugins.install_help"))
                .font(theme::regular(12.0))
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let response = widgets::text_field(
                ui,
                "plugin-source",
                &mut app.settings_ui.plugin_source,
                t("settings.plugins.source_hint"),
                340.0,
            );
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let source = app.settings_ui.plugin_source.trim().to_string();
            let clicked = widgets::Button::primary(t("settings.plugins.install"))
                .icon(icons::DOWNLOAD_SIMPLE)
                .small()
                .enabled(!running && !source.is_empty())
                .show(ui)
                .clicked();
            if (clicked || enter) && !running && !source.is_empty() {
                start_install(app, vec![source]);
            }
            if widgets::Button::new(t("settings.plugins.choose_folder"))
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
                    let last = job
                        .log
                        .last()
                        .cloned()
                        .unwrap_or_else(|| t("settings.plugins.preparing").into());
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
                        RichText::new(tf(
                            "settings.plugins.installed",
                            &[("icon", &icons::CHECK_CIRCLE), ("names", &names.join(", "))],
                        ))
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
                    t("settings.plugins.hide_details")
                } else {
                    t("settings.plugins.show_details")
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
                        if widgets::Button::new(t("settings.plugins.remove"))
                            .small()
                            .enabled(!running)
                            .show(ui)
                            .clicked()
                        {
                            action = Some((false, entry.clone()));
                        }
                        if widgets::Button::new(t("settings.plugins.update"))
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
                        RichText::new(tf("settings.plugins.stale", &[("version", &entry.built_for)]))
                            .font(theme::regular(11.5))
                            .color(palette.orange),
                    );
                }
            }
            if !stale.is_empty() {
                ui.add_space(4.0);
                if widgets::Button::new(t("settings.plugins.rebuild_all"))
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
                    Ok(()) => app.notify(tf("settings.plugins.removed_restart", &[("name", &entry.package)])),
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
    page_header(ui, t("settings.title"), t("settings.subtitle"));
    ui.add_space(10.0);
    let mut section = app.settings_ui.section;
    widgets::segmented(
        ui,
        "settings-section",
        &mut section,
        &[
            (Section::General, t("settings.sections.general")),
            (Section::Files, t("settings.sections.files")),
            (Section::Daily, t("settings.sections.daily")),
            (Section::Audio, t("settings.sections.audio")),
            (Section::Sync, t("settings.sections.sync")),
            (Section::Plugins, t("settings.sections.plugins")),
            (Section::Mcp, t("settings.sections.assistant")),
            (Section::Keys, t("settings.sections.keys")),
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
    widgets::section_title(ui, t("settings.general.appearance"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.general.theme"),
            t("settings.general.follows_system"),
            |ui| {
                let mut theme_choice = app.settings.theme.clone();
                if combo(
                    ui,
                    "theme",
                    &mut theme_choice,
                    &[
                        ("system", t("settings.general.system")),
                        ("light", t("settings.general.light")),
                        ("dark", t("settings.general.dark")),
                    ],
                ) {
                    app.set_theme(ctx, &theme_choice);
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.general.language"),
            t("settings.general.follows_system"),
            |ui| {
                let mut language_choice = app.settings.language.clone();
                let mut options = vec![("system", t("settings.general.system"))];
                options.extend(sooth_i18n::Language::ALL.iter().map(|l| (l.code(), l.native_name())));
                if combo(ui, "language", &mut language_choice, &options) {
                    app.set_language(&language_choice);
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.general.font_size"),
            t("settings.general.font_size_detail"),
            |ui| {
                let mut size = app.settings.editor_font_size;
                if ui.add(egui::Slider::new(&mut size, 11.0..=24.0).step_by(0.5)).changed() {
                    app.settings.editor_font_size = size;
                    app.save_settings();
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.general.readable_width"),
            t("settings.general.readable_width_detail"),
            |ui| {
                if widgets::toggle(ui, &mut app.settings.readable_width).changed() {
                    app.save_settings();
                }
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.general.split_sync"),
            t("settings.general.split_sync_detail"),
            |ui| {
                if widgets::toggle(ui, &mut app.settings.split_sync).changed() {
                    app.save_settings();
                }
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.general.default_mode"), "", |ui| {
            let mut mode = app.settings.default_mode.clone();
            if combo(
                ui,
                "default-mode",
                &mut mode,
                &[
                    ("source", t("settings.general.mode_source")),
                    ("reading", t("settings.general.mode_reading")),
                    ("split", t("settings.general.mode_split")),
                ],
            ) {
                app.settings.default_mode = mode;
                app.save_settings();
            }
        });
    });
    widgets::section_title(ui, t("settings.general.window"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.general.keep_in_tray"),
            t("settings.general.keep_in_tray_detail"),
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
                t("settings.general.autostart"),
                t("settings.general.autostart_detail"),
                |ui| {
                    if widgets::toggle(ui, &mut autostart).changed()
                        && let Err(err) = crate::services::autostart::set(autostart)
                    {
                        app.error(tf("settings.general.autostart_failed", &[("error", &err)]));
                    }
                },
            );
        }
    });
    widgets::section_title(ui, t("settings.general.vault"));
    group(ui, |ui| {
        let root = app
            .vault
            .as_ref()
            .map(|v| v.root.to_string_lossy().to_string())
            .unwrap_or_default();
        row(ui, t("settings.general.vault_folder"), &root, |ui| {
            if widgets::Button::new(t("settings.general.open"))
                .icon(icons::FOLDER_OPEN)
                .small()
                .show(ui)
                .clicked()
            {
                commands::run(app, ctx, "open-vault-folder");
            }
            if widgets::Button::new(t("settings.general.switch"))
                .small()
                .show(ui)
                .clicked()
            {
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
        RichText::new(t("settings.files.obsidian_note"))
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    let mut changes: Vec<(&str, serde_json::Value)> = Vec::new();
    group(ui, |ui| {
        row(ui, t("settings.files.new_location"), "", |ui| {
            if combo(
                ui,
                "new-location",
                &mut config.new_file_location,
                &[
                    ("root", t("settings.files.location_root")),
                    ("current", t("settings.files.location_current")),
                    ("folder", t("settings.files.location_folder")),
                ],
            ) {
                changes.push(("newFileLocation", config.new_file_location.clone().into()));
            }
        });
        if config.new_file_location == "folder" {
            widgets::separator(ui);
            row(ui, t("settings.files.new_folder"), "", |ui| {
                if widgets::text_field(
                    ui,
                    "new-folder-path",
                    &mut config.new_file_folder,
                    t("settings.files.new_folder_hint"),
                    220.0,
                )
                .lost_focus()
                {
                    changes.push(("newFileFolderPath", config.new_file_folder.clone().into()));
                }
            });
        }
        widgets::separator(ui);
        row(
            ui,
            t("settings.files.attachments"),
            t("settings.files.attachments_detail"),
            |ui| {
                if widgets::text_field(ui, "attachments", &mut config.attachment_folder, "/", 220.0).lost_focus() {
                    changes.push(("attachmentFolderPath", config.attachment_folder.clone().into()));
                }
            },
        );
    });
    group(ui, |ui| {
        row(ui, t("settings.files.link_format"), "", |ui| {
            if combo(
                ui,
                "link-format",
                &mut config.new_link_format,
                &[
                    ("shortest", t("settings.files.link_shortest")),
                    ("relative", t("settings.files.link_relative")),
                    ("absolute", t("settings.files.link_absolute")),
                ],
            ) {
                changes.push(("newLinkFormat", config.new_link_format.clone().into()));
            }
        });
        widgets::separator(ui);
        row(
            ui,
            t("settings.files.wikilinks"),
            t("settings.files.wikilinks_detail"),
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
            t("settings.files.update_links"),
            t("settings.files.update_links_detail"),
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
        RichText::new(t("settings.daily.obsidian_note"))
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    widgets::section_title(ui, t("settings.daily.title"));
    group(ui, |ui| {
        let preview = sooth_vault::moment::format(sooth_vault::moment::now(), &daily.format);
        row(
            ui,
            t("settings.daily.name_format"),
            &tf("settings.daily.today", &[("preview", &preview)]),
            |ui| {
                save_daily |=
                    widgets::text_field(ui, "daily-format", &mut daily.format, "YYYY-MM-DD", 220.0).lost_focus();
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.daily.folder"), "", |ui| {
            save_daily |= widgets::text_field(
                ui,
                "daily-folder",
                &mut daily.folder,
                t("content.daily_folder_hint"),
                220.0,
            )
            .lost_focus();
        });
        widgets::separator(ui);
        row(
            ui,
            t("settings.daily.template"),
            t("settings.daily.template_detail"),
            |ui| {
                save_daily |= widgets::text_field(
                    ui,
                    "daily-template",
                    &mut daily.template,
                    t("content.daily_template_hint"),
                    220.0,
                )
                .lost_focus();
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.daily.organize"),
            t("settings.daily.organize_detail"),
            |ui| {
                if widgets::Button::new(t("settings.daily.organize_button"))
                    .small()
                    .show(ui)
                    .clicked()
                {
                    organize = true;
                }
            },
        );
    });
    widgets::section_title(ui, t("settings.templates.title"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.templates.folder"),
            t("settings.templates.folder_detail"),
            |ui| {
                save_templates |= widgets::text_field(
                    ui,
                    "templates-folder",
                    &mut templates.folder,
                    t("content.templates_folder_hint"),
                    220.0,
                )
                .lost_focus();
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.templates.date_format"), "", |ui| {
            save_templates |=
                widgets::text_field(ui, "templates-date", &mut templates.date_format, "YYYY-MM-DD", 220.0).lost_focus();
        });
        widgets::separator(ui);
        row(ui, t("settings.templates.time_format"), "", |ui| {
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

fn part_label(part: Part) -> &'static str {
    match part {
        Part::Audio => t("settings.disk.part_audio"),
        Part::ImportedAudio => t("settings.disk.part_imported_audio"),
        Part::Screens => t("settings.disk.part_screens"),
        Part::Transcripts => t("settings.disk.part_transcripts"),
        Part::Trash => t("settings.disk.part_trash"),
        Part::Vault => t("settings.disk.part_vault"),
        Part::Cache => t("settings.disk.part_cache"),
        Part::Other => t("settings.disk.part_other"),
    }
}

fn part_detail(part: Part, slice: Slice) -> String {
    match part {
        Part::Audio => tn("settings.disk.recordings", slice.items, &[]),
        Part::ImportedAudio => tn("settings.disk.imported_files", slice.items, &[]),
        Part::Screens => tn("settings.disk.images", slice.items, &[]),
        Part::Transcripts => tn("settings.disk.texts", slice.items, &[]),
        Part::Trash => tn("settings.disk.trash", slice.items, &[]),
        Part::Vault => tn("settings.disk.vault_files", slice.items, &[]),
        Part::Cache => t("settings.disk.cache_detail").into(),
        Part::Other => t("settings.disk.other_detail").into(),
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
    widgets::section_title(ui, t("settings.disk.title"));
    let palette = Palette::of(ui.ctx());
    let mut refresh = false;
    group(ui, |ui| {
        let Some(usage) = app.settings_ui.disk.clone() else {
            row(ui, t("settings.disk.calculating"), "", |ui| {
                ui.add(egui::Spinner::new().size(14.0));
            });
            return;
        };
        let total = usage.total();
        let detail = match usage.free {
            Some(free) => tf("settings.disk.everything_free", &[("free", &size_label(free))]),
            None => t("settings.disk.everything").into(),
        };
        row(
            ui,
            &tf("settings.disk.total", &[("size", &size_label(total))]),
            &detail,
            |ui| {
                if widgets::icon_button(ui, icons::ARROW_CLOCKWISE, t("settings.disk.refresh")).clicked() {
                    refresh = true;
                }
                if widgets::Button::new(t("settings.disk.open_folder"))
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
            },
        );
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
    widgets::section_title(ui, t("settings.audio.recording"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.audio.auto_record"),
            t("settings.audio.auto_record_detail"),
            |ui| {
                widgets::toggle(ui, &mut audio.auto_record);
            },
        );
        widgets::separator(ui);
        let platform = sooth_screen::platform();
        let capture_hint = match platform {
            sooth_screen::Platform::Portal => t("settings.audio.capture_portal"),
            sooth_screen::Platform::PortalUnavailable => {
                sooth_screen::portal_problem().unwrap_or(t("settings.audio.capture_no_pipewire"))
            }
            sooth_screen::Platform::X11 => t("settings.audio.capture_x11"),
            sooth_screen::Platform::Gdi => t("settings.audio.capture_gdi"),
            sooth_screen::Platform::Unsupported => t("settings.audio.capture_unsupported"),
        };
        row(
            ui,
            t("settings.audio.screen_auto"),
            t("settings.audio.screen_auto_detail"),
            |ui| {
                widgets::toggle(ui, &mut audio.screen_auto);
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.audio.screen_manual"), capture_hint, |ui| {
            widgets::toggle(ui, &mut audio.screen_manual);
        });
        if let Some(err) = app.recording.auto_detect_error.lock().ok().and_then(|e| e.clone()) {
            ui.label(
                RichText::new(tf("settings.audio.detection_unavailable", &[("error", &err)]))
                    .font(theme::regular(11.5))
                    .color(palette.orange),
            );
        }
        widgets::separator(ui);
        row(
            ui,
            t("settings.audio.min_duration"),
            t("settings.audio.min_duration_detail"),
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
            t("settings.audio.system_audio"),
            t("settings.audio.system_audio_detail"),
            |ui| {
                combo(
                    ui,
                    "mix-mode",
                    &mut audio.mix_mode,
                    &[
                        ("stereo_split", t("settings.audio.stereo_split")),
                        ("mono_sum", t("settings.audio.mono_sum")),
                    ],
                );
            },
        );
        widgets::separator(ui);
        let recordings_root = sooth_recordings::root().display().to_string();
        row(
            ui,
            t("settings.audio.recordings_folder"),
            &tf("settings.audio.recordings_folder_detail", &[("path", &recordings_root)]),
            |ui| {
                if widgets::Button::new(t("settings.audio.open"))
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
        row(ui, t("settings.audio.meetings_folder"), "", |ui| {
            widgets::text_field(
                ui,
                "meetings-folder",
                &mut audio.meetings_folder,
                t("content.meetings_folder_hint"),
                220.0,
            );
        });
        widgets::separator(ui);
        row(
            ui,
            t("settings.audio.import"),
            t("settings.audio.import_detail"),
            |ui| {
                if widgets::Button::new(t("settings.audio.import_button"))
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
    widgets::section_title(ui, t("settings.transcription.title"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.transcription.auto"),
            t("settings.transcription.auto_detail"),
            |ui| {
                widgets::toggle(ui, &mut audio.auto_transcribe);
            },
        );
        widgets::separator(ui);
        row(
            ui,
            t("settings.transcription.where"),
            t("settings.transcription.where_detail"),
            |ui| {
                combo(
                    ui,
                    "stt-mode",
                    &mut audio.stt_mode,
                    &[
                        ("remote", t("settings.transcription.remote")),
                        ("local", t("settings.transcription.local")),
                    ],
                );
            },
        );
        widgets::separator(ui);
        if audio.stt_mode == "remote" {
            row(ui, t("settings.transcription.server_url"), "", |ui| {
                widgets::text_field(ui, "stt-url", &mut audio.stt_url, "http://127.0.0.1:8765", 260.0);
            });
        } else {
            row(
                ui,
                t("settings.transcription.model"),
                t("settings.transcription.model_detail"),
                |ui| {
                    combo(
                        ui,
                        "stt-model",
                        &mut audio.local_model,
                        &[
                            (sooth_transcribe::local::DEFAULT_MODEL, "Qwen3-ASR 1.7B"),
                            (sooth_transcribe::local::SMALL_MODEL, "Qwen3-ASR 0.6B"),
                        ],
                    );
                },
            );
            widgets::separator(ui);
            row(ui, "llama-server", t("settings.transcription.llama_detail"), |ui| {
                widgets::text_field(ui, "llama-bin", &mut audio.llama_bin, "/usr/bin/llama-server", 260.0);
            });
        }
        widgets::separator(ui);
        row(
            ui,
            t("settings.transcription.language"),
            t("settings.transcription.language_detail"),
            |ui| {
                combo(ui, "stt-lang", &mut audio.stt_language, &transcription_languages());
            },
        );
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

fn transcription_languages() -> Vec<(&'static str, &'static str)> {
    vec![
        ("", t("settings.transcription.auto_language")),
        ("pt", t("settings.transcription.languages.pt")),
        ("en", t("settings.transcription.languages.en")),
        ("es", t("settings.transcription.languages.es")),
        ("fr", t("settings.transcription.languages.fr")),
        ("de", t("settings.transcription.languages.de")),
        ("it", t("settings.transcription.languages.it")),
        ("ja", t("settings.transcription.languages.ja")),
        ("zh", t("settings.transcription.languages.zh")),
        ("ko", t("settings.transcription.languages.ko")),
        ("ru", t("settings.transcription.languages.ru")),
        ("ar", t("settings.transcription.languages.ar")),
        ("hi", t("settings.transcription.languages.hi")),
        ("nl", t("settings.transcription.languages.nl")),
        ("pl", t("settings.transcription.languages.pl")),
        ("tr", t("settings.transcription.languages.tr")),
        ("vi", t("settings.transcription.languages.vi")),
        ("id", t("settings.transcription.languages.id")),
        ("th", t("settings.transcription.languages.th")),
        ("uk", t("settings.transcription.languages.uk")),
        ("cs", t("settings.transcription.languages.cs")),
    ]
}

fn sync(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let source = match app.sync_ui.source {
        Some(sooth_sync::SettingsSource::Sooth) => t("settings.sync.source_sooth"),
        Some(sooth_sync::SettingsSource::ObsidianGit) => t("settings.sync.source_obsidian_git"),
        _ => t("settings.sync.source_default"),
    };
    ui.label(
        RichText::new(source)
            .font(theme::regular(12.0))
            .color(palette.text_secondary),
    );
    ui.add_space(8.0);
    let mut settings = app.sync_ui.settings.clone();
    widgets::section_title(ui, t("settings.sync.automatic"));
    group(ui, |ui| {
        row(
            ui,
            t("settings.sync.interval"),
            t("settings.sync.interval_detail"),
            |ui| {
                ui.add(
                    egui::DragValue::new(&mut settings.auto_save_interval)
                        .range(0.0..=1440.0)
                        .speed(1.0),
                );
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.sync.after_edit"), "autoBackupAfterFileChange", |ui| {
            widgets::toggle(ui, &mut settings.auto_backup_after_file_change);
        });
        widgets::separator(ui);
        row(
            ui,
            t("settings.sync.pull_interval"),
            t("settings.sync.pull_interval_detail"),
            |ui| {
                ui.add(
                    egui::DragValue::new(&mut settings.auto_pull_interval)
                        .range(0.0..=1440.0)
                        .speed(1.0),
                );
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.sync.pull_on_open"), "", |ui| {
            widgets::toggle(ui, &mut settings.auto_pull_on_boot);
        });
    });
    widgets::section_title(ui, "Commits");
    group(ui, |ui| {
        row(
            ui,
            t("settings.sync.message"),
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
        row(ui, t("settings.sync.auto_message"), "", |ui| {
            widgets::text_field(
                ui,
                "auto-commit-msg",
                &mut settings.auto_commit_message,
                "vault backup: {{date}}",
                260.0,
            );
        });
        widgets::separator(ui);
        row(ui, t("settings.sync.date_format"), "", |ui| {
            widgets::text_field(
                ui,
                "commit-date",
                &mut settings.commit_date_format,
                "YYYY-MM-DD HH:mm:ss",
                260.0,
            );
        });
        widgets::separator(ui);
        row(ui, t("settings.sync.list_files"), "", |ui| {
            widgets::toggle(ui, &mut settings.list_changed_files_in_message_body);
        });
    });
    widgets::section_title(ui, t("settings.sync.pull_push"));
    group(ui, |ui| {
        row(ui, t("settings.sync.method"), "", |ui| {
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
                    ("reset", t("settings.sync.reset")),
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
        row(ui, t("settings.sync.pull_before_push"), "", |ui| {
            widgets::toggle(ui, &mut settings.pull_before_push);
        });
        widgets::separator(ui);
        row(ui, t("settings.sync.disable_push"), "", |ui| {
            widgets::toggle(ui, &mut settings.disable_push);
        });
        widgets::separator(ui);
        row(
            ui,
            t("settings.sync.subfolder"),
            t("settings.sync.subfolder_detail"),
            |ui| {
                widgets::text_field(ui, "base-path", &mut settings.base_path, "", 220.0);
            },
        );
    });
    widgets::section_title(ui, "GitHub");
    group(ui, |ui| {
        row(ui, t("settings.sync.remote"), "", |ui| {
            if widgets::Button::new(t("settings.sync.save")).small().show(ui).clicked() {
                let url = app.sync_ui.remote_input.clone();
                app.run_sync(crate::services::sync::Operation::SetRemote(url));
            }
            widgets::text_field(
                ui,
                "remote-url",
                &mut app.sync_ui.remote_input,
                t("settings.sync.remote_hint"),
                260.0,
            );
        });
        widgets::separator(ui);
        row(ui, "Token (HTTPS)", t("settings.sync.token_detail"), |ui| {
            if widgets::icon_button(
                ui,
                if app.settings_ui.show_token {
                    icons::EYE_SLASH
                } else {
                    icons::EYE
                },
                t("settings.sync.show"),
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
        });
    });
    ui.horizontal(|ui| {
        if widgets::Button::new(t("settings.sync.write_obsidian"))
            .small()
            .show(ui)
            .on_hover_text(t("settings.sync.write_obsidian_hover"))
            .clicked()
            && let Some(vault) = &app.vault
        {
            match sooth_sync::write_obsidian_settings(&vault.root, &settings) {
                Ok(()) => app.notify(t("settings.sync.copied")),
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
    widgets::section_title(ui, t("settings.plugins.folders"));
    ui.label(
        RichText::new(t("settings.plugins.folders_help"))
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
            t("settings.plugins.dir_hint"),
            360.0,
        );
        if widgets::Button::new(t("settings.plugins.add_folder"))
            .small()
            .show(ui)
            .clicked()
            && !app.settings_ui.plugin_dir_input.trim().is_empty()
        {
            let dir = app.settings_ui.plugin_dir_input.trim().to_string();
            app.settings.plugin_dirs.push(dir);
            app.settings_ui.plugin_dir_input.clear();
            app.save_settings();
            commands::run(app, &ui.ctx().clone(), "rescan-plugins");
        }
        if widgets::Button::new(t("settings.plugins.rescan"))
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
            t("settings.plugins.empty_title"),
            t("settings.plugins.empty_detail"),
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
        widgets::section_title(ui, t("settings.plugins.not_loaded"));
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
        RichText::new(t("settings.mcp.intro"))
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
            if widgets::Button::new(t("settings.mcp.copy_command"))
                .icon(icons::COPY)
                .small()
                .show(ui)
                .clicked()
            {
                ui.ctx().copy_text(stdio.clone());
            }
            if !binary.exists() {
                ui.label(
                    RichText::new(t("settings.mcp.binary_missing"))
                        .font(theme::regular(11.5))
                        .color(palette.orange),
                );
            }
        });
        ui.add_space(4.0);
    });
    widgets::section_title(ui, t("settings.mcp.your_day"));
    let mut briefing = app.settings.briefing;
    group(ui, |ui| {
        row(
            ui,
            t("settings.mcp.briefing"),
            t("settings.mcp.briefing_detail"),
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
            t("settings.mcp.serve_http"),
            t("settings.mcp.serve_http_detail"),
            |ui| {
                changed |= widgets::toggle(ui, &mut enabled).changed();
            },
        );
        widgets::separator(ui);
        row(ui, t("settings.mcp.port"), "", |ui| {
            if widgets::text_field(ui, "mcp-port", &mut app.settings.mcp_port, "8976", 90.0).lost_focus() {
                changed = true;
            }
        });
        if enabled {
            let url = format!("http://127.0.0.1:{}/mcp", app.settings.mcp_port);
            widgets::separator(ui);
            row(ui, t("settings.mcp.address"), &url, |ui| {
                let running = app.mcp.running();
                ui.label(
                    RichText::new(if running {
                        t("settings.mcp.running")
                    } else {
                        t("settings.mcp.stopped")
                    })
                    .font(theme::medium(12.0))
                    .color(if running { palette.green } else { palette.orange }),
                );
                if widgets::Button::new(t("settings.mcp.copy")).small().show(ui).clicked() {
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
            (t("settings.keys.bold_italic"), "Ctrl+B / Ctrl+I"),
            (t("settings.keys.insert_link"), "Ctrl+K"),
            (t("settings.keys.toggle_task"), "Ctrl+Enter"),
            (t("settings.keys.follow_link"), t("settings.keys.ctrl_click")),
            (t("settings.keys.open_link_tab"), t("settings.keys.ctrl_shift_click")),
            (t("settings.keys.go_to_tab"), "Ctrl+1..9"),
            (t("settings.keys.previous_tab"), "Ctrl+Shift+Tab"),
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
