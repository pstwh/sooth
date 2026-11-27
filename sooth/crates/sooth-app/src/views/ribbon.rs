use egui::{Align2, Color32, CursorIcon, Frame, Margin, Sense, Ui, vec2};
use sooth_api::icons;
use sooth_api::theme::{self, Palette};
use sooth_audio::RecorderState;

use crate::app::App;
use crate::commands;
use crate::workspace::TabKind;

fn ribbon_button(
    ui: &mut Ui,
    icon: &str,
    tooltip: &str,
    selected: bool,
    color: Option<Color32>,
    dot: Option<Color32>,
) -> bool {
    let palette = Palette::of(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::click());
    if selected {
        sooth_api::glass::panel(ui.painter(), rect, 8, palette.selected(), &palette, true);
    } else if response.hovered() {
        ui.painter().rect_filled(rect, 8, palette.fill);
    }
    let tint = color.unwrap_or(if selected || response.hovered() {
        palette.text
    } else {
        palette.text_secondary
    });
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        if selected {
            theme::icon_fill(16.0)
        } else {
            theme::regular(16.0)
        },
        tint,
    );
    if let Some(dot) = dot {
        ui.painter().circle_filled(rect.right_top() + vec2(-6.0, 6.0), 3.0, dot);
    }
    response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(tooltip)
        .clicked()
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    egui::Panel::left("ribbon")
        .exact_size(40.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(Frame::new().inner_margin(Margin {
            left: 2,
            right: 4,
            top: 6,
            bottom: 8,
        }))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let active = app.tabs.get(app.active).map(|t| match &t.kind {
                TabKind::Graph(_) => 1,
                TabKind::Recordings => 2,
                TabKind::Settings => 3,
                _ => 0,
            });
            let today = chrono::Local::now().date_naive();
            let daily = app
                .active_path()
                .zip(app.vault.as_ref())
                .is_some_and(|(p, v)| p == v.daily_note_path(today));
            let mut run: Option<&str> = None;
            let mut plugin_run = None;
            let mut page_run: Option<(usize, sooth_api::Panel)> = None;
            if ribbon_button(
                ui,
                icons::SIDEBAR_SIMPLE,
                "Mostrar ou ocultar a barra lateral",
                false,
                None,
                None,
            ) {
                app.settings.left_open = !app.settings.left_open;
                app.save_settings();
            }
            ui.add_space(6.0);
            if ribbon_button(ui, icons::MAGNIFYING_GLASS, "Troca rápida (Ctrl+O)", false, None, None) {
                run = Some("switcher");
            }
            if ribbon_button(
                ui,
                icons::CALENDAR_DOT,
                "Nota de hoje (Ctrl+Shift+D)",
                daily,
                None,
                None,
            ) {
                run = Some("daily");
            }
            if crate::views::briefing::available(app) {
                let fresh = crate::views::briefing::has_news(app);
                if ribbon_button(
                    ui,
                    icons::SUN,
                    "Seu dia: resumo do que está previsto para hoje",
                    app.home == Some(crate::app::Home::Today),
                    None,
                    fresh.then_some(palette.orange),
                ) {
                    run = Some("briefing");
                }
            }
            if ribbon_button(ui, icons::GRAPH, "Grafo (Ctrl+G)", active == Some(1), None, None) {
                run = Some("graph");
            }
            let status = app.transcription.status();
            let pending = status.pending.len() + usize::from(status.current.is_some());
            let label = if pending > 0 {
                format!("Gravações · {pending} transcrevendo")
            } else {
                "Gravações".to_string()
            };
            if ribbon_button(
                ui,
                icons::WAVEFORM,
                &label,
                active == Some(2),
                None,
                (pending > 0).then_some(palette.accent),
            ) {
                run = Some("recordings");
            }
            let pages = app.plugins.all_pages();
            for (plugin, page) in &pages {
                let open = app.tabs.get(app.active).is_some_and(
                    |t| matches!(&t.kind, TabKind::PluginPage { plugin: p, id, .. } if p == plugin && id == &page.id),
                );
                let icon = if page.icon.is_empty() {
                    icons::PUZZLE_PIECE
                } else {
                    page.icon.as_str()
                };
                if ribbon_button(ui, icon, &page.title, open && app.home.is_none(), None, None) {
                    page_run = Some((*plugin, page.clone()));
                }
            }
            let ribbon: Vec<(usize, sooth_api::Command)> = app
                .plugins
                .all_commands()
                .into_iter()
                .filter(|(_, c)| c.in_ribbon)
                .collect();
            if !ribbon.is_empty() {
                ui.add_space(4.0);
                let (line, _) = ui.allocate_exact_size(vec2(32.0, 1.0), Sense::hover());
                ui.painter().hline(
                    line.x_range().shrink(6.0),
                    line.center().y,
                    egui::Stroke::new(1.0, palette.separator),
                );
                ui.add_space(4.0);
                for (plugin, command) in &ribbon {
                    let icon = if command.icon.is_empty() {
                        icons::PUZZLE_PIECE
                    } else {
                        command.icon.as_str()
                    };
                    if ribbon_button(ui, icon, &command.name, false, None, None) {
                        plugin_run = Some((*plugin, command.id.clone()));
                    }
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                if ribbon_button(ui, icons::GEAR_SIX, "Ajustes (Ctrl+,)", active == Some(3), None, None) {
                    run = Some("settings");
                }
                let recording = app.recording.snapshot().state != RecorderState::Idle;
                let tooltip = if recording {
                    "Parar e salvar a gravação (Ctrl+Shift+R)"
                } else if app.settings.audio.auto_record {
                    "Gravar (Ctrl+Shift+R) · gravação automática ligada"
                } else {
                    "Gravar (Ctrl+Shift+R) · entra na nota aberta ou vira uma nota de reunião"
                };
                let icon = if recording { icons::STOP } else { icons::RECORD };
                let dot = (app.settings.audio.auto_record && !recording).then_some(palette.accent);
                if ribbon_button(ui, icon, tooltip, recording, Some(palette.red), dot) {
                    run = Some("record");
                }
            });
            if let Some(id) = run {
                if id == "record" {
                    app.update_destination();
                }
                commands::run(app, &ctx, id);
            }
            if let Some((plugin, page)) = page_run {
                app.open_plugin_page(plugin, &page);
            }
            if let Some((plugin, id)) = plugin_run {
                commands::run_plugin(app, plugin, &id);
            }
        });
}
