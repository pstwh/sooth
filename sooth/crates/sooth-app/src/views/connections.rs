use egui::{
    Align, Align2, Color32, CursorIcon, Frame, Id, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::App;
use crate::i18n::{t, tf, tn};
use crate::services::connections::{self, PRESETS, Probe, Probes};
use crate::settings::McpServer;

#[derive(Default)]
pub struct ConnectionsState {
    pub probes: Probes,
    draft: Option<Draft>,
    import: Option<Import>,
    probed_builtin: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Transport {
    Local,
    Http,
    Sse,
}

struct Draft {
    index: Option<usize>,
    name: String,
    description: String,
    transport: Transport,
    command: String,
    env: String,
    url: String,
    headers: String,
    error: Option<String>,
}

struct Import {
    source: String,
    servers: Vec<(bool, McpServer)>,
}

impl Draft {
    fn from_server(index: Option<usize>, server: &McpServer) -> Self {
        Self {
            index,
            name: server.name.clone(),
            description: server.description.clone(),
            transport: match server.transport.as_str() {
                "http" => Transport::Http,
                "sse" => Transport::Sse,
                _ => Transport::Local,
            },
            command: connections::join_command_line(&server.command, &server.args),
            env: connections::format_pairs(&server.env, "="),
            url: server.url.clone(),
            headers: connections::format_pairs(&server.headers, ": "),
            error: None,
        }
    }

    fn to_server(&self, enabled: bool, expose: bool) -> Result<McpServer, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(t("connections.name_required").into());
        }
        if name == connections::BUILTIN_NAME {
            return Err(t("connections.name_reserved").into());
        }
        let mut server = McpServer {
            name: name.to_string(),
            enabled,
            expose: expose && self.transport != Transport::Sse,
            description: self.description.trim().to_string(),
            ..Default::default()
        };
        match self.transport {
            Transport::Local => {
                let mut parts = connections::split_command_line(&self.command);
                if parts.is_empty() {
                    return Err(t("connections.server_command_required").into());
                }
                server.transport = "stdio".into();
                server.command = parts.remove(0);
                server.args = parts;
                server.env = connections::parse_pairs(&self.env, '=');
            }
            Transport::Http | Transport::Sse => {
                let url = self.url.trim();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return Err(t("connections.url_invalid").into());
                }
                server.transport = if self.transport == Transport::Sse {
                    "sse"
                } else {
                    "http"
                }
                .into();
                server.url = url.to_string();
                server.headers = connections::parse_pairs(&self.headers, ':');
            }
        }
        Ok(server)
    }
}

fn probe_chip(ui: &mut Ui, probe: Option<Probe>) {
    let palette = Palette::of(ui.ctx());
    let (text, fg, bg, tooltip) = match probe {
        None => (
            t("connections.probe_untested").to_string(),
            palette.text_tertiary,
            palette.fill,
            String::new(),
        ),
        Some(Probe::Running) => (
            t("connections.probe_testing").to_string(),
            palette.text_secondary,
            palette.fill,
            String::new(),
        ),
        Some(Probe::Ready(tools)) => (
            tn("connections.probe_tools", tools.len() as u64, &[]),
            palette.green,
            palette.green.gamma_multiply(0.14),
            tools.join(", "),
        ),
        Some(Probe::NeedsLogin) => (
            t("connections.probe_needs_login").to_string(),
            palette.orange,
            palette.orange_soft,
            t("connections.probe_needs_login_hint").to_string(),
        ),
        Some(Probe::Failed(error)) => (
            t("connections.probe_failed").to_string(),
            palette.red,
            palette.red_soft,
            error,
        ),
    };
    let response = widgets::chip(ui, &text, fg, bg);
    if !tooltip.is_empty() {
        response.on_hover_text(tooltip);
    }
}

fn icon_badge(ui: &mut Ui, icon: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    ui.painter().rect_filled(rect, 10, color.gamma_multiply(0.13));
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, icon, theme::regular(17.0), color);
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    let Some(vault_root) = app.vault.as_ref().map(|v| v.root.clone()) else {
        widgets::empty_state(
            ui,
            icons::PLUGS_CONNECTED,
            t("connections.no_vault_title"),
            t("connections.no_vault_body"),
        );
        return;
    };
    if !app.connections.probed_builtin {
        app.connections.probed_builtin = true;
        app.connections
            .probes
            .start(connections::builtin(&vault_root), ctx.clone());
        for server in app
            .settings
            .mcp_servers
            .iter()
            .filter(|s| s.enabled && s.transport != "sse")
        {
            app.connections.probes.start(server.clone(), ctx.clone());
        }
    }
    let mut changed = false;
    let mut edit: Option<usize> = None;
    let mut remove: Option<usize> = None;
    let mut test: Option<McpServer> = None;
    let mut add_preset: Option<usize> = None;
    let mut import_from: Option<(String, std::path::PathBuf)> = None;
    egui::ScrollArea::vertical()
        .id_salt("connections")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width().min(780.0);
            let margin = ((ui.available_width() - width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new(t("connections.title"))
                            .font(theme::bold(26.0))
                            .extra_letter_spacing(-0.6)
                            .color(palette.text),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(t("connections.subtitle"))
                                .font(theme::regular(13.5))
                                .color(palette.text_secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(18.0);
                    widgets::group(ui, |ui| {
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            icon_badge(ui, icons::BRAIN, palette.accent);
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(t("connections.builtin_title"))
                                        .font(theme::semibold(14.0))
                                        .color(palette.text),
                                );
                                ui.label(
                                    RichText::new(t("connections.builtin_detail"))
                                        .font(theme::regular(12.0))
                                        .color(palette.text_secondary),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                widgets::chip(ui, t("connections.always_on"), palette.accent, palette.accent_soft);
                                probe_chip(ui, app.connections.probes.get(connections::BUILTIN_NAME));
                            });
                        });
                        ui.add_space(10.0);
                    });
                    ui.add_space(10.0);
                    for (index, server) in app.settings.mcp_servers.iter_mut().enumerate() {
                        widgets::group(ui, |ui| {
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let preset = PRESETS.iter().find(|p| p.name == server.name);
                                let icon = preset.map(|p| p.icon).unwrap_or(icons::PLUG);
                                icon_badge(
                                    ui,
                                    icon,
                                    if server.enabled {
                                        palette.text
                                    } else {
                                        palette.text_tertiary
                                    },
                                );
                                ui.vertical(|ui| {
                                    ui.set_max_width(width - 330.0);
                                    ui.label(
                                        RichText::new(&server.name)
                                            .font(theme::semibold(14.0))
                                            .color(palette.text),
                                    );
                                    let detail = if !server.description.is_empty() {
                                        server.description.clone()
                                    } else if server.transport == "stdio" {
                                        connections::join_command_line(&server.command, &server.args)
                                    } else {
                                        server.url.clone()
                                    };
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(detail)
                                                .font(theme::regular(12.0))
                                                .color(palette.text_secondary),
                                        )
                                        .truncate(),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if widgets::toggle(ui, &mut server.enabled)
                                        .on_hover_text(t("connections.toggle_tooltip"))
                                        .changed()
                                    {
                                        changed = true;
                                        if server.enabled && server.transport != "sse" {
                                            test = Some(server.clone());
                                        }
                                    }
                                    if widgets::icon_button(ui, icons::TRASH, t("connections.remove")).clicked() {
                                        remove = Some(index);
                                    }
                                    if widgets::icon_button(ui, icons::PENCIL_SIMPLE, t("connections.edit")).clicked() {
                                        edit = Some(index);
                                    }
                                    if server.transport != "sse"
                                        && widgets::icon_button(ui, icons::ARROW_CLOCKWISE, t("connections.retest"))
                                            .clicked()
                                    {
                                        test = Some(server.clone());
                                    }
                                    if server.enabled {
                                        probe_chip(ui, app.connections.probes.get(&server.name));
                                    } else {
                                        widgets::chip(ui, t("connections.off"), palette.text_tertiary, palette.fill);
                                    }
                                });
                            });
                            if server.enabled && server.transport != "sse" {
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    ui.add_space(42.0);
                                    if widgets::toggle(ui, &mut server.expose).changed() {
                                        changed = true;
                                    }
                                    let prefix = mcp_client::tool_prefix(&server.name);
                                    ui.label(
                                        RichText::new(t("connections.expose_label"))
                                            .font(theme::regular(12.0))
                                            .color(palette.text_secondary),
                                    )
                                    .on_hover_text(tf("connections.expose_tooltip", &[("prefix", &prefix)]));
                                });
                            }
                            ui.add_space(10.0);
                        });
                        ui.add_space(8.0);
                    }
                    ui.add_space(14.0);
                    widgets::section_title(ui, t("connections.add"));
                    ui.add_space(6.0);
                    let columns = 3usize;
                    let card_width = ((width - 12.0 * (columns as f32 - 1.0)) / columns as f32).floor();
                    let mut cards: Vec<Option<usize>> = (0..PRESETS.len()).map(Some).collect();
                    cards.push(None);
                    for chunk in cards.chunks(columns) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            for card in chunk {
                                let (icon, name, description) = match card {
                                    Some(i) => (PRESETS[*i].icon, PRESETS[*i].title(), PRESETS[*i].description()),
                                    None => (
                                        icons::PLUS,
                                        t("connections.custom_title"),
                                        t("connections.custom_description"),
                                    ),
                                };
                                let added = card.is_some_and(|i| {
                                    app.settings.mcp_servers.iter().any(|s| s.name == PRESETS[i].name)
                                });
                                if preset_card(ui, icon, name, description, added, card_width) {
                                    add_preset = Some(card.unwrap_or(usize::MAX));
                                }
                            }
                        });
                        ui.add_space(12.0);
                    }
                    ui.add_space(8.0);
                    let sources: Vec<(String, std::path::PathBuf, usize)> = connections::import_sources()
                        .into_iter()
                        .map(|(name, path)| {
                            let count = connections::read_external(&path)
                                .iter()
                                .filter(|s| !app.settings.mcp_servers.iter().any(|m| m.name == s.name))
                                .count();
                            (name, path, count)
                        })
                        .filter(|(_, _, count)| *count > 0)
                        .collect();
                    if !sources.is_empty() {
                        widgets::section_title(ui, t("connections.import_section"));
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            for (name, path, count) in sources {
                                let label = tn("connections.import_source", count as u64, &[("name", &name)]);
                                if widgets::Button::new(&label)
                                    .icon(icons::DOWNLOAD_SIMPLE)
                                    .show(ui)
                                    .clicked()
                                {
                                    import_from = Some((name, path));
                                }
                            }
                        });
                    }
                    ui.add_space(30.0);
                });
            });
        });
    if let Some(index) = remove {
        app.settings.mcp_servers.remove(index);
        changed = true;
    }
    if let Some(index) = edit
        && let Some(server) = app.settings.mcp_servers.get(index)
    {
        app.connections.draft = Some(Draft::from_server(Some(index), server));
    }
    if let Some(card) = add_preset {
        let server = PRESETS
            .get(card)
            .map(connections::from_preset)
            .unwrap_or_else(|| McpServer {
                transport: "stdio".into(),
                ..Default::default()
            });
        app.connections.draft = Some(Draft::from_server(None, &server));
    }
    if let Some((source, path)) = import_from {
        let existing: Vec<String> = app.settings.mcp_servers.iter().map(|s| s.name.clone()).collect();
        let servers = connections::read_external(&path)
            .into_iter()
            .filter(|s| !existing.contains(&s.name))
            .map(|s| (true, s))
            .collect();
        app.connections.import = Some(Import { source, servers });
    }
    if let Some(server) = test {
        app.connections.probes.start(server, ctx.clone());
    }
    editor(app, &ctx, &mut changed);
    import_dialog(app, &ctx, &mut changed);
    if changed {
        app.save_settings();
    }
}

fn preset_card(ui: &mut Ui, icon: &str, name: &str, description: &str, added: bool, width: f32) -> bool {
    let palette = Palette::of(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(vec2(width, 64.0), if added { Sense::hover() } else { Sense::click() });
    let hovered = response.hovered() && !added;
    ui.painter().rect(
        rect,
        12,
        if hovered { palette.well } else { palette.surface },
        Stroke::new(1.0, palette.rim),
        StrokeKind::Inside,
    );
    let badge = Rect::from_min_size(rect.min + vec2(12.0, 15.0), vec2(34.0, 34.0));
    ui.painter().rect_filled(badge, 10, palette.fill);
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        icon,
        theme::regular(17.0),
        palette.text,
    );
    ui.painter().text(
        pos2(badge.max.x + 10.0, rect.min.y + 15.0),
        Align2::LEFT_TOP,
        name,
        theme::semibold(13.0),
        palette.text,
    );
    let text_rect = Rect::from_min_max(
        pos2(badge.max.x + 10.0, rect.min.y + 33.0),
        pos2(rect.max.x - 10.0, rect.max.y),
    );
    let mut job =
        egui::text::LayoutJob::simple_singleline(description.to_string(), theme::regular(11.5), palette.text_secondary);
    job.wrap = egui::text::TextWrapping::truncate_at_width(text_rect.width());
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(text_rect.min, galley, palette.text_secondary);
    let corner = pos2(rect.max.x - 18.0, rect.min.y + 20.0);
    if added {
        ui.painter().text(
            corner,
            Align2::CENTER_CENTER,
            icons::CHECK_CIRCLE,
            theme::icon_fill(15.0),
            palette.green,
        );
    } else if hovered {
        ui.painter().text(
            corner,
            Align2::CENTER_CENTER,
            icons::PLUS,
            theme::regular(14.0),
            palette.accent,
        );
    }
    let response = if added {
        response.on_hover_text(t("connections.already_added"))
    } else {
        response.on_hover_cursor(CursorIcon::PointingHand)
    };
    response.clicked()
}

fn field(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui.ctx());
    ui.label(
        RichText::new(label)
            .font(theme::medium(12.5))
            .color(palette.text_secondary),
    );
    ui.add_space(3.0);
    add(ui);
    ui.add_space(10.0);
}

fn multiline(ui: &mut Ui, id: &str, text: &mut String, hint: &str) {
    let palette = Palette::of(ui.ctx());
    Frame::new()
        .fill(palette.well)
        .corner_radius(8)
        .stroke(Stroke::new(1.0, palette.rim))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::multiline(text)
                    .id_salt(id)
                    .font(theme::mono(12.5))
                    .hint_text(hint)
                    .frame(Frame::NONE)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
        });
}

fn editor(app: &mut App, ctx: &egui::Context, changed: &mut bool) {
    let Some(draft) = app.connections.draft.as_mut() else {
        return;
    };
    let palette = Palette::of(ctx);
    let mut close = false;
    let mut save = false;
    let modal = egui::Modal::new(Id::unique("connection-editor"))
        .backdrop_color(palette.backdrop)
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, palette.rim))
                .shadow(palette.card_shadow())
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    let width = 480.0;
                    ui.set_width(width);
                    ui.label(
                        RichText::new(if draft.index.is_some() {
                            t("connections.edit_title")
                        } else {
                            t("connections.new_title")
                        })
                        .font(theme::bold(18.0))
                        .color(palette.text),
                    );
                    ui.add_space(14.0);
                    field(ui, t("connections.field_name"), |ui| {
                        widgets::text_field(
                            ui,
                            "connection-name",
                            &mut draft.name,
                            t("connections.field_name_hint"),
                            width,
                        );
                    });
                    field(ui, t("connections.field_description"), |ui| {
                        widgets::text_field(
                            ui,
                            "connection-description",
                            &mut draft.description,
                            t("connections.field_description_hint"),
                            width,
                        );
                    });
                    field(ui, t("connections.field_type"), |ui| {
                        widgets::segmented(
                            ui,
                            "connection-transport",
                            &mut draft.transport,
                            &[
                                (Transport::Local, t("connections.transport_local")),
                                (Transport::Http, t("connections.transport_http")),
                                (Transport::Sse, t("connections.transport_sse")),
                            ],
                        );
                    });
                    match draft.transport {
                        Transport::Local => {
                            field(ui, t("connections.field_command"), |ui| {
                                widgets::text_field(
                                    ui,
                                    "connection-command",
                                    &mut draft.command,
                                    t("connections.field_command_hint"),
                                    width,
                                );
                            });
                            field(ui, t("connections.field_env"), |ui| {
                                multiline(ui, "connection-env", &mut draft.env, "API_KEY=...");
                            });
                        }
                        Transport::Http | Transport::Sse => {
                            field(ui, t("connections.field_url"), |ui| {
                                widgets::text_field(ui, "connection-url", &mut draft.url, "https://…/mcp", width);
                            });
                            field(ui, t("connections.field_headers"), |ui| {
                                multiline(ui, "connection-headers", &mut draft.headers, "Authorization: Bearer …");
                            });
                        }
                    }
                    if let Some(error) = &draft.error {
                        ui.label(RichText::new(error).font(theme::regular(12.5)).color(palette.red));
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::Button::primary(t("connections.save"))
                                .min_width(96.0)
                                .show(ui)
                                .clicked()
                            {
                                save = true;
                            }
                            if widgets::Button::new(t("connections.cancel")).show(ui).clicked() {
                                close = true;
                            }
                        });
                    });
                });
        });
    if modal.should_close() {
        close = true;
    }
    if save {
        let (enabled, expose) = draft
            .index
            .and_then(|i| app.settings.mcp_servers.get(i))
            .map(|s| (s.enabled, s.expose))
            .unwrap_or((true, false));
        match draft.to_server(enabled, expose) {
            Ok(server) => {
                let duplicate = app
                    .settings
                    .mcp_servers
                    .iter()
                    .enumerate()
                    .any(|(i, s)| s.name == server.name && Some(i) != draft.index);
                if duplicate {
                    draft.error = Some(t("connections.name_taken").into());
                } else {
                    if let Some(old) = draft.index.and_then(|i| app.settings.mcp_servers.get_mut(i)) {
                        *old = server.clone();
                    } else {
                        app.settings.mcp_servers.push(server.clone());
                    }
                    if server.transport != "sse" {
                        app.connections.probes.start(server, ctx.clone());
                    }
                    *changed = true;
                    close = true;
                }
            }
            Err(e) => draft.error = Some(e),
        }
    }
    if close {
        app.connections.draft = None;
    }
}

fn import_dialog(app: &mut App, ctx: &egui::Context, changed: &mut bool) {
    let Some(import) = app.connections.import.as_mut() else {
        return;
    };
    let palette = Palette::of(ctx);
    let mut close = false;
    let mut confirm = false;
    let modal = egui::Modal::new(Id::unique("connection-import"))
        .backdrop_color(palette.backdrop)
        .frame(Frame::NONE)
        .show(ctx, |ui| {
            Frame::new()
                .fill(palette.surface)
                .corner_radius(14)
                .stroke(Stroke::new(1.0, palette.rim))
                .shadow(palette.card_shadow())
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(460.0);
                    ui.label(
                        RichText::new(tf("connections.import_title", &[("source", &import.source)]))
                            .font(theme::bold(18.0))
                            .color(palette.text),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(t("connections.import_body"))
                            .font(theme::regular(12.5))
                            .color(palette.text_secondary),
                    );
                    ui.add_space(12.0);
                    for (selected, server) in &mut import.servers {
                        ui.horizontal(|ui| {
                            ui.checkbox(selected, "");
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&server.name)
                                        .font(theme::medium(13.0))
                                        .color(palette.text),
                                );
                                let detail = if server.transport == "stdio" {
                                    connections::join_command_line(&server.command, &server.args)
                                } else {
                                    server.url.clone()
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(detail)
                                            .font(theme::mono(11.5))
                                            .color(palette.text_tertiary),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                        ui.add_space(6.0);
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let count = import.servers.iter().filter(|(s, _)| *s).count();
                            if widgets::Button::primary(&tf("connections.import_confirm", &[("count", &count)]))
                                .enabled(count > 0)
                                .show(ui)
                                .clicked()
                            {
                                confirm = true;
                            }
                            if widgets::Button::new(t("connections.cancel")).show(ui).clicked() {
                                close = true;
                            }
                        });
                    });
                });
        });
    if modal.should_close() {
        close = true;
    }
    if confirm {
        for (selected, server) in import.servers.drain(..) {
            if selected {
                if server.transport != "sse" {
                    app.connections.probes.start(server.clone(), ctx.clone());
                }
                app.settings.mcp_servers.push(server);
            }
        }
        *changed = true;
        close = true;
    }
    if close {
        app.connections.import = None;
    }
}
