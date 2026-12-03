use std::path::PathBuf;

use egui::{Align, Align2, Color32, CursorIcon, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::{App, Home};
use crate::i18n::{t, tf, tn};
use crate::services::connections::{self, AGENTS, Agent};
use crate::services::terminal::{Colors, TerminalSession};
use crate::views::terminal::{self, TerminalView};

#[derive(Default)]
pub struct AssistantState {
    pub session: Option<TerminalSession>,
    pub view: TerminalView,
    pub agent: String,
    pub vault: Option<PathBuf>,
    pub signature: String,
    pub error: Option<String>,
    pub picking: bool,
    pub choice: String,
    pub focus_next: bool,
    pub pending_paste: Option<String>,
    pub started_at: Option<std::time::Instant>,
}

impl AssistantState {
    pub fn running(&mut self) -> bool {
        self.session.as_mut().is_some_and(|s| s.alive())
    }
}

pub fn signature(app: &App) -> String {
    let Some(vault) = app.vault.as_ref() else {
        return String::new();
    };
    let servers = connections::active_servers(&vault.root, &app.settings.mcp_servers);
    serde_json::to_string(&connections::claude_config(&servers)).unwrap_or_default()
}

fn agent_icon(agent: &Agent) -> (&'static str, Color32) {
    match agent.id {
        "claude" => (icons::SPARKLE, theme::rgb(0xD97757)),
        "codex" => (icons::CODE, theme::rgb(0x10A37F)),
        _ => (icons::TERMINAL_WINDOW, theme::rgb(0x6E7781)),
    }
}

pub fn start(app: &mut App, ui: &Ui, rect: Rect) {
    let Some(vault) = app.vault.as_ref() else {
        return;
    };
    let root = vault.root.clone();
    let agent = app.settings.assistant_agent.clone();
    let servers = connections::active_servers(&root, &app.settings.mcp_servers);
    let spec = match connections::launch_spec(&agent, &app.settings.assistant_command, &root, &servers) {
        Ok(spec) => spec,
        Err(e) => {
            app.assistant.error = Some(e);
            return;
        }
    };
    let palette = Palette::of(ui.ctx());
    let colors = Colors {
        foreground: [palette.text.r(), palette.text.g(), palette.text.b()],
        background: [palette.surface.r(), palette.surface.g(), palette.surface.b()],
    };
    let (rows, cols) = terminal::grid_for(ui, rect);
    app.assistant.session = None;
    match TerminalSession::spawn(&spec, rows, cols, colors, ui.ctx().clone()) {
        Ok(session) => {
            app.assistant.session = Some(session);
            app.assistant.view = TerminalView::default();
            app.assistant.agent = agent;
            app.assistant.vault = Some(root);
            app.assistant.signature = signature(app);
            app.assistant.error = None;
            app.assistant.picking = false;
            app.assistant.focus_next = true;
            app.assistant.started_at = Some(std::time::Instant::now());
        }
        Err(e) => app.assistant.error = Some(tf("assistant.open_failed", &[("error", &e)])),
    }
}

pub fn stop(app: &mut App) {
    app.assistant.session = None;
    app.assistant.agent.clear();
}

pub fn mention(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\" ")
    } else {
        format!("@{path} ")
    }
}

pub fn mention_active_note(app: &mut App) {
    let Some(path) = app.tabs.get(app.active).and_then(|t| t.path()).map(str::to_string) else {
        return;
    };
    if let Some(session) = &app.assistant.session {
        session.paste(&mention(&path));
        app.assistant.focus_next = true;
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if app.vault.is_none() {
        widgets::empty_state(
            ui,
            icons::SPARKLE,
            t("assistant.no_vault_title"),
            t("assistant.no_vault_body"),
        );
        return;
    }
    let vault_root = app.vault.as_ref().map(|v| v.root.clone());
    if app.assistant.session.is_some() && app.assistant.vault != vault_root {
        stop(app);
    }
    let area = ui.available_rect_before_wrap();
    if app.assistant.session.is_none()
        && !app.assistant.picking
        && app.assistant.error.is_none()
        && connections::agent(&app.settings.assistant_agent).is_some_and(connections::agent_installed)
        && (app.settings.assistant_agent != "custom" || !app.settings.assistant_command.trim().is_empty())
    {
        start(app, ui, area.with_min_y(area.min.y + 40.0));
    }
    if app.assistant.session.is_none() || app.assistant.picking {
        picker(app, ui);
        return;
    }
    session_view(app, ui, area);
}

fn session_view(app: &mut App, ui: &mut Ui, area: Rect) {
    let palette = Palette::of(ui.ctx());
    let alive = app.assistant.running();
    let agent = connections::agent(&app.assistant.agent);
    let changed = app.assistant.signature != signature(app);
    let server_count = app
        .vault
        .as_ref()
        .map(|v| {
            connections::active_servers(&v.root, &app.settings.mcp_servers).len()
                + connections::exposed(&app.settings.mcp_servers).count()
        })
        .unwrap_or(0);
    let header = Rect::from_min_size(area.min, vec2(area.width(), 32.0));
    let mut restart = false;
    let mut switch = false;
    let mut open_connections = false;
    let mut mention = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(header), |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(agent) = agent {
                let (icon, color) = agent_icon(agent);
                let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                ui.painter().rect_filled(rect, 8, color.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon,
                    theme::icon_fill(14.0),
                    color,
                );
                ui.label(
                    RichText::new(agent.label())
                        .font(theme::semibold(14.0))
                        .color(palette.text),
                );
            }
            if alive {
                widgets::pulsing_dot(ui, palette.green, 3.5);
            } else {
                widgets::dot(ui, palette.text_tertiary, 3.5);
            }
            let title = app.assistant.session.as_ref().map(|s| s.title()).unwrap_or_default();
            let subtitle = if !alive {
                t("assistant.status_ended").to_string()
            } else if title.is_empty() {
                t("assistant.status_ready").to_string()
            } else {
                title
            };
            ui.add(
                egui::Label::new(
                    RichText::new(subtitle)
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                )
                .truncate(),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if widgets::icon_button(ui, icons::ARROWS_LEFT_RIGHT, t("assistant.switch")).clicked() {
                    switch = true;
                }
                if widgets::icon_button(ui, icons::ARROW_CLOCKWISE, t("assistant.new_conversation")).clicked() {
                    restart = true;
                }
                let has_note = app.tabs.get(app.active).and_then(|t| t.path()).is_some();
                if has_note
                    && widgets::Button::new(t("assistant.mention_note"))
                        .icon(icons::AT)
                        .small()
                        .show(ui)
                        .on_hover_text(t("assistant.mention_note_tooltip"))
                        .clicked()
                {
                    mention = true;
                }
                let (label, fg, bg) = if changed {
                    (
                        t("assistant.connections_changed").to_string(),
                        palette.orange,
                        palette.orange_soft,
                    )
                } else {
                    (
                        tn("assistant.connection_count", server_count as u64, &[]),
                        palette.text_secondary,
                        palette.fill,
                    )
                };
                let response = connection_chip(ui, &label, fg, bg);
                if response.clicked() {
                    if changed {
                        restart = true;
                    } else {
                        open_connections = true;
                    }
                }
            });
        });
    });
    let hint_height = 20.0;
    let body = Rect::from_min_max(
        pos2(area.min.x, header.max.y + 8.0),
        pos2(area.max.x, area.max.y - hint_height),
    );
    if let Some(session) = app.assistant.session.as_mut() {
        terminal::show(ui, body, session, &mut app.assistant.view);
    }
    let ready_for_paste = app
        .assistant
        .started_at
        .is_some_and(|t| t.elapsed() > std::time::Duration::from_millis(3500));
    if alive && app.assistant.pending_paste.is_some() {
        if ready_for_paste {
            if let (Some(text), Some(session)) = (app.assistant.pending_paste.take(), app.assistant.session.as_ref()) {
                session.paste(&text);
                app.assistant.focus_next = true;
            }
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
    }
    if app.assistant.focus_next {
        ui.memory_mut(|m| m.request_focus(terminal::terminal_id()));
        app.assistant.focus_next = false;
    }
    if !alive {
        let card = Rect::from_center_size(pos2(body.center().x, body.max.y - 56.0), vec2(360.0, 64.0));
        ui.painter().rect(
            card,
            12,
            palette.surface,
            Stroke::new(1.0, palette.rim),
            StrokeKind::Inside,
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(card.shrink2(vec2(16.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(
                    RichText::new(t("assistant.conversation_ended"))
                        .font(theme::medium(13.0))
                        .color(palette.text),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::Button::primary(t("assistant.start_again"))
                        .icon(icons::PLAY)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        restart = true;
                    }
                });
            });
        });
    }
    let hint = Rect::from_min_max(pos2(area.min.x + 4.0, body.max.y + 3.0), pos2(area.max.x, area.max.y));
    widgets::text_truncated(
        ui.painter(),
        hint.left_center(),
        Align2::LEFT_CENTER,
        t("assistant.terminal_hint"),
        theme::regular(11.0),
        palette.text_tertiary,
        hint.width() - 8.0,
    );
    if mention {
        mention_active_note(app);
    }
    if restart {
        start(app, ui, body);
    }
    if switch {
        app.assistant.picking = true;
        app.assistant.choice = app.settings.assistant_agent.clone();
    }
    if open_connections {
        app.home = Some(Home::Connections);
    }
}

fn connection_chip(ui: &mut Ui, label: &str, fg: Color32, bg: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(label.to_string(), theme::medium(11.5), fg);
    let size = vec2(galley.size().x + 34.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    ui.painter()
        .rect_filled(rect, 12, if response.hovered() { bg.gamma_multiply(1.4) } else { bg });
    ui.painter().text(
        pos2(rect.min.x + 14.0, rect.center().y),
        Align2::CENTER_CENTER,
        icons::PLUGS_CONNECTED,
        theme::regular(12.0),
        fg,
    );
    ui.painter().galley(
        pos2(rect.min.x + 25.0, rect.center().y - galley.size().y / 2.0),
        galley,
        fg,
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn picker(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    if app.assistant.choice.is_empty() {
        app.assistant.choice = if app.settings.assistant_agent.is_empty() {
            AGENTS
                .iter()
                .find(|a| a.id != "custom" && connections::agent_installed(a))
                .map(|a| a.id.to_string())
                .unwrap_or_else(|| "claude".into())
        } else {
            app.settings.assistant_agent.clone()
        };
    }
    let mut begin = false;
    let mut cancel = false;
    egui::ScrollArea::vertical()
        .id_salt("assistant-picker")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width().min(760.0);
            let margin = ((ui.available_width() - width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(28.0);
                    ui.label(
                        RichText::new(t("assistant.picker_title"))
                            .font(theme::bold(26.0))
                            .extra_letter_spacing(-0.6)
                            .color(palette.text),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(t("assistant.picker_subtitle"))
                                .font(theme::regular(13.5))
                                .color(palette.text_secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(20.0);
                    let card_width = ((width - 24.0) / 3.0).floor();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        for agent in AGENTS.iter() {
                            if agent_card(ui, agent, app.assistant.choice == agent.id, card_width) {
                                app.assistant.choice = agent.id.to_string();
                            }
                        }
                    });
                    ui.add_space(14.0);
                    let chosen = connections::agent(&app.assistant.choice);
                    if let Some(agent) = chosen {
                        if agent.id == "custom" {
                            ui.label(
                                RichText::new(t("assistant.command"))
                                    .font(theme::medium(12.5))
                                    .color(palette.text_secondary),
                            );
                            ui.add_space(2.0);
                            widgets::text_field(
                                ui,
                                "assistant-command",
                                &mut app.settings.assistant_command,
                                t("assistant.command_hint"),
                                width,
                            );
                            ui.add_space(10.0);
                        } else if !connections::agent_installed(agent) {
                            install_hint(ui, agent);
                            ui.add_space(10.0);
                        }
                    }
                    if let Some(error) = &app.assistant.error {
                        ui.label(RichText::new(error).font(theme::regular(12.5)).color(palette.red));
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        let ready = chosen.is_some_and(|a| {
                            connections::agent_installed(a)
                                && (a.id != "custom" || !app.settings.assistant_command.trim().is_empty())
                        });
                        if widgets::Button::primary(t("assistant.start"))
                            .icon(icons::PLAY)
                            .enabled(ready)
                            .min_width(120.0)
                            .show(ui)
                            .clicked()
                        {
                            begin = true;
                        }
                        if app.assistant.session.is_some()
                            && widgets::Button::new(t("assistant.back_to_conversation"))
                                .show(ui)
                                .clicked()
                        {
                            cancel = true;
                        }
                    });
                    ui.add_space(26.0);
                    connected_sources(app, ui);
                });
            });
        });
    if cancel {
        app.assistant.picking = false;
    }
    if begin {
        app.settings.assistant_agent = app.assistant.choice.clone();
        app.save_settings();
        app.assistant.error = None;
        let rect = ui.max_rect();
        start(app, ui, rect.with_min_y(rect.min.y + 40.0));
    }
}

fn agent_card(ui: &mut Ui, agent: &Agent, selected: bool, width: f32) -> bool {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, 150.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let stroke = if selected {
        Stroke::new(1.5, palette.accent)
    } else if response.hovered() {
        Stroke::new(1.0, palette.text_tertiary)
    } else {
        Stroke::new(1.0, palette.rim)
    };
    ui.painter().rect(rect, 14, palette.surface, stroke, StrokeKind::Inside);
    let (icon, color) = agent_icon(agent);
    let badge = Rect::from_min_size(rect.min + vec2(16.0, 16.0), vec2(34.0, 34.0));
    ui.painter().rect_filled(badge, 10, color.gamma_multiply(0.14));
    ui.painter().text(
        badge.center(),
        Align2::CENTER_CENTER,
        icon,
        theme::icon_fill(18.0),
        color,
    );
    if selected {
        ui.painter().text(
            pos2(rect.max.x - 18.0, rect.min.y + 22.0),
            Align2::CENTER_CENTER,
            icons::CHECK_CIRCLE,
            theme::icon_fill(16.0),
            palette.accent,
        );
    }
    ui.painter().text(
        pos2(rect.min.x + 16.0, rect.min.y + 64.0),
        Align2::LEFT_TOP,
        agent.label(),
        theme::semibold(15.0),
        palette.text,
    );
    let description = ui.painter().layout(
        agent.description().to_string(),
        theme::regular(12.0),
        palette.text_secondary,
        width - 32.0,
    );
    ui.painter().galley(
        pos2(rect.min.x + 16.0, rect.min.y + 86.0),
        description,
        palette.text_secondary,
    );
    let installed = connections::agent_installed(agent);
    if !installed {
        let galley =
            ui.painter()
                .layout_no_wrap(t("assistant.not_installed").into(), theme::medium(10.5), palette.orange);
        let chip = Rect::from_min_size(
            pos2(rect.max.x - galley.size().x - 26.0, rect.max.y - 28.0),
            galley.size() + vec2(12.0, 6.0),
        );
        ui.painter().rect_filled(chip, 8, palette.orange_soft);
        ui.painter().galley(chip.min + vec2(6.0, 3.0), galley, palette.orange);
    }
    response.clicked()
}

fn install_hint(ui: &mut Ui, agent: &Agent) {
    let palette = Palette::of(ui.ctx());
    widgets::group(ui, |ui| {
        ui.add_space(10.0);
        ui.label(
            RichText::new(tf("assistant.install_title", &[("agent", &agent.label())]))
                .font(theme::medium(13.0))
                .color(palette.text),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(t("assistant.install_body"))
                .font(theme::regular(12.5))
                .color(palette.text_secondary),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            egui::Frame::new()
                .fill(palette.code_bg)
                .corner_radius(8)
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(RichText::new(agent.install).font(theme::mono(12.5)).color(palette.text));
                });
            if widgets::icon_button(ui, icons::COPY, t("assistant.copy")).clicked() {
                ui.ctx().copy_text(agent.install.to_string());
            }
        });
        ui.add_space(10.0);
    });
}

fn connected_sources(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let Some(vault) = app.vault.as_ref() else {
        return;
    };
    let servers = connections::active_servers(&vault.root, &app.settings.mcp_servers);
    ui.label(
        RichText::new(t("assistant.connected_to"))
            .font(theme::medium(12.5))
            .color(palette.text_secondary),
    );
    ui.add_space(6.0);
    let mut open = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for server in &servers {
            let label = if server.name == connections::BUILTIN_NAME {
                t("assistant.builtin_source").to_string()
            } else {
                server.name.clone()
            };
            widgets::chip(ui, &label, palette.text, palette.fill);
        }
        for server in connections::exposed(&app.settings.mcp_servers) {
            widgets::chip(
                ui,
                &tf("assistant.via_sooth", &[("name", &server.name)]),
                palette.text,
                palette.fill,
            );
        }
        if connection_chip(
            ui,
            t("assistant.manage_connections"),
            palette.accent,
            palette.accent_soft,
        )
        .clicked()
        {
            open = true;
        }
    });
    if open {
        app.home = Some(Home::Connections);
    }
}
