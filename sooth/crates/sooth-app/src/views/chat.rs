use std::path::Path;

use egui::{
    Align, Event, Frame, Key, Layout, Margin, Modifiers, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2,
};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};

use crate::app::{App, Home};
use crate::markdown::render::{self, Env};
use crate::plugins::HostAction;
use crate::services::connections;

fn active_path(app: &App) -> Option<String> {
    if app.home.is_some() {
        return None;
    }
    app.tabs.get(app.active).and_then(|t| t.path()).map(str::to_string)
}

pub fn send(app: &mut App, ctx: &egui::Context, message: &str) {
    let Some(root) = app.vault.as_ref().map(|v| v.root.clone()) else {
        return;
    };
    let servers = connections::active_servers(&root, &app.settings.mcp_servers);
    let agent = app.settings.assistant_agent.clone();
    let active = active_path(app);
    app.side_chat
        .send(message, &agent, &root, &servers, active.as_deref(), ctx.clone());
}

fn thumbnail(app: &mut App, ui: &mut Ui, path: &Path, height: f32) -> egui::Response {
    let key = format!("chat-image:{}", path.display());
    match app.media.image(&key, path) {
        Some(texture) => {
            let size = texture.size_vec2();
            let width = (height * size.x / size.y.max(1.0)).clamp(height * 0.5, height * 3.0);
            ui.add(egui::Image::new((texture.id(), vec2(width, height))).corner_radius(6))
                .on_hover_text(path.display().to_string())
        }
        None => {
            let palette = Palette::of(ui.ctx());
            let (rect, response) = ui.allocate_exact_size(vec2(height, height), Sense::hover());
            ui.painter().rect_filled(rect, 6, palette.fill);
            response
        }
    }
}

fn proposals(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let pending = app.pending_proposals();
    if pending.is_empty() {
        return;
    }
    for item in pending {
        let open_here = active_path(app).as_deref() == Some(item.proposal.path.as_str());
        Frame::new()
            .fill(palette.surface)
            .corner_radius(10)
            .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.4)))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(icons::SPARKLE)
                            .font(theme::icon_fill(12.0))
                            .color(palette.accent),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("Sugestão: {}", sooth_vault::stem_of(&item.proposal.path)))
                                .font(theme::semibold(12.5))
                                .color(palette.text),
                        )
                        .truncate(),
                    );
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(&item.proposal.summary)
                            .font(theme::regular(11.5))
                            .color(palette.text_secondary),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if widgets::Button::primary("Aprovar")
                        .icon(icons::CHECK)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        app.actions.push(HostAction::ResolveProposal {
                            id: item.proposal.id.clone(),
                            accepted: true,
                            applied: false,
                        });
                    }
                    if widgets::Button::new("Reprovar")
                        .icon(icons::X)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        app.actions.push(HostAction::ResolveProposal {
                            id: item.proposal.id.clone(),
                            accepted: false,
                            applied: false,
                        });
                    }
                    let exists = app
                        .vault
                        .as_ref()
                        .is_some_and(|v| v.files.contains_key(&item.proposal.path));
                    if !open_here && exists && widgets::Button::plain("Ver prévia").small().show(ui).clicked() {
                        app.actions.push(HostAction::Open {
                            path: item.proposal.path.clone(),
                            new_tab: false,
                        });
                    }
                });
            });
        ui.add_space(6.0);
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    let agent = connections::agent(&app.settings.assistant_agent)
        .filter(|a| a.id != "custom" && connections::agent_installed(a));
    let Some(agent) = agent else {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                RichText::new("Escolha o Claude Code ou o Codex na aba Assistente para conversar aqui sobre o que você está vendo.")
                    .font(theme::regular(12.5))
                    .color(palette.text_secondary),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        if widgets::Button::primary("Escolher assistente")
            .icon(icons::SPARKLE)
            .small()
            .show(ui)
            .clicked()
        {
            app.home = Some(Home::Assistant);
            app.assistant.picking = true;
        }
        return;
    };
    let active = active_path(app);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(icons::SPARKLE)
                .font(theme::icon_fill(12.0))
                .color(palette.accent),
        );
        ui.label(
            RichText::new(agent.name)
                .font(theme::semibold(12.5))
                .color(palette.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !app.side_chat.turns.is_empty()
                && widgets::icon_button_ex(ui, icons::ARROW_CLOCKWISE, "Nova conversa", 22.0, None).clicked()
            {
                app.side_chat.reset();
            }
        });
    });
    if let Some(path) = &active {
        ui.add(
            egui::Label::new(
                RichText::new(format!("Vendo: {}", sooth_vault::name_of(path)))
                    .font(theme::regular(11.0))
                    .color(palette.text_tertiary),
            )
            .truncate(),
        );
    }
    ui.add_space(6.0);
    let input_height = if app.side_chat.attachments.is_empty() {
        92.0
    } else {
        148.0
    };
    let list_height = (ui.available_height() - input_height).max(80.0);
    ScrollArea::vertical()
        .id_salt("side-chat")
        .max_height(list_height)
        .min_scrolled_height(list_height)
        .stick_to_bottom(true)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            if app.side_chat.turns.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Pergunte sobre o que está aberto ou peça uma mudança, como \"organize este desenho\" ou \"resuma esta nota em tópicos\". As mudanças chegam como sugestão, com prévia para você aprovar ou reprovar.",
                        )
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                    )
                    .wrap(),
                );
            }
            let turns = app.side_chat.turns.clone();
            let running = app.side_chat.running();
            let last = turns.len().saturating_sub(1);
            for (index, turn) in turns.iter().enumerate() {
                if turn.user {
                    ui.with_layout(Layout::top_down(Align::Max), |ui| {
                        Frame::new()
                            .fill(palette.accent_soft)
                            .corner_radius(10)
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_max_width(ui.available_width() * 0.85);
                                if !turn.images.is_empty() {
                                    ui.horizontal_wrapped(|ui| {
                                        for image in &turn.images {
                                            thumbnail(app, ui, image, 64.0);
                                        }
                                    });
                                }
                                if !turn.text.is_empty() {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&turn.text).font(theme::regular(13.0)).color(palette.text),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    });
                    continue;
                }
                for tool in &turn.tools {
                    ui.label(
                        RichText::new(format!("{}  {tool}", icons::CIRCLE_NOTCH))
                            .font(theme::regular(11.0))
                            .color(palette.text_tertiary),
                    );
                }
                if !turn.text.is_empty()
                    && let Some(vault) = app.vault.as_ref()
                {
                    let mut env = Env {
                        vault,
                        media: &mut app.media,
                        actions: &mut app.actions,
                        plugins: None,
                        source: active.as_deref().unwrap_or(""),
                        depth: 1,
                        font_size: 13.0,
                        dark: app.dark,
                        line_marks: None,
                        find: "",
                    };
                    render::render(ui, &turn.text, &mut env, 0);
                }
                if running && index == last {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(12.0).color(palette.text_tertiary));
                        ui.label(
                            RichText::new("pensando…")
                                .font(theme::regular(11.5))
                                .color(palette.text_tertiary),
                        );
                    });
                }
            }
            if let Some(error) = &app.side_chat.error {
                ui.add(
                    egui::Label::new(RichText::new(error).font(theme::regular(12.0)).color(palette.red)).wrap(),
                );
            }
            ui.add_space(4.0);
            proposals(app, ui);
        });
    ui.add_space(6.0);
    let mut submit = false;
    Frame::new()
        .fill(palette.surface)
        .corner_radius(10)
        .stroke(Stroke::new(1.0, palette.rim))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if !app.side_chat.attachments.is_empty() {
                let mut remove = None;
                ui.horizontal_wrapped(|ui| {
                    for (index, path) in app.side_chat.attachments.clone().iter().enumerate() {
                        thumbnail(app, ui, path, 48.0);
                        if widgets::icon_button_ex(ui, icons::X, "Remover a imagem", 18.0, None).clicked() {
                            remove = Some(index);
                        }
                    }
                });
                if let Some(index) = remove {
                    app.side_chat.attachments.remove(index);
                }
                ui.add_space(4.0);
            }
            let response = ui.add(
                TextEdit::multiline(&mut app.side_chat.input)
                    .id_salt("side-chat-input")
                    .hint_text("Pergunte ou peça uma mudança… (Ctrl+V cola imagens)")
                    .font(theme::regular(13.0))
                    .frame(Frame::NONE)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            if response.has_focus() {
                let pasted: Vec<std::sync::Arc<egui::ColorImage>> = ui.input(|i| {
                    i.events
                        .iter()
                        .filter_map(|event| match event {
                            Event::PasteImage(image) => Some(image.clone()),
                            _ => None,
                        })
                        .collect()
                });
                for image in pasted {
                    if let Err(err) = app.side_chat.attach_image(&image) {
                        app.side_chat.error = Some(format!("Não foi possível colar a imagem: {err}"));
                    }
                }
            }
            let shift = ui.input(|i| i.modifiers.shift);
            if response.has_focus() && !shift && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                submit = true;
            }
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Enter envia · Shift+Enter quebra linha")
                        .font(theme::regular(10.5))
                        .color(palette.text_tertiary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if app.side_chat.running() {
                        if widgets::icon_button_ex(ui, icons::STOP, "Parar", 24.0, Some(palette.red)).clicked() {
                            app.side_chat.stop();
                        }
                    } else if widgets::round_button(
                        ui,
                        icons::ARROW_UP,
                        24.0,
                        palette.accent,
                        egui::Color32::WHITE,
                        "Enviar",
                    )
                    .clicked()
                    {
                        submit = true;
                    }
                });
            });
        });
    if submit && !app.side_chat.running() {
        let message = std::mem::take(&mut app.side_chat.input);
        let message = message.trim_end_matches('\n').to_string();
        if message.trim().is_empty() && app.side_chat.attachments.is_empty() {
            return;
        }
        send(app, &ctx, &message);
    }
}
