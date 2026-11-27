use egui::{Align, Color32, Frame, Id, Layout, Margin, RichText, ScrollArea, Stroke, Ui, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::proposals::{DiffLine, diff_lines};

use crate::plugins::{HostAction, PendingProposal};

const CONTEXT: usize = 2;

pub fn header(ui: &mut Ui, pending: &PendingProposal, actions: &mut Vec<HostAction>, toggle: Option<&mut bool>) {
    let palette = Palette::of(ui.ctx());
    Frame::new()
        .fill(palette.accent_soft)
        .corner_radius(10)
        .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.35)))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::containers::Sides::new().shrink_left().wrap().show(
                ui,
                |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(icons::SPARKLE)
                                    .font(theme::icon_fill(13.0))
                                    .color(palette.accent),
                            );
                            ui.label(
                                RichText::new("Sugestão do assistente")
                                    .font(theme::semibold(13.5))
                                    .color(palette.text),
                            );
                        });
                        if !pending.proposal.summary.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&pending.proposal.summary)
                                        .font(theme::regular(12.0))
                                        .color(palette.text_secondary),
                                )
                                .wrap(),
                            );
                        }
                        if pending.stale {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "O arquivo mudou depois da sugestão: aprovar substitui essas mudanças.",
                                    )
                                    .font(theme::regular(12.0))
                                    .color(palette.orange),
                                )
                                .wrap(),
                            );
                        }
                    });
                },
                |ui| {
                    if widgets::Button::primary("Aprovar")
                        .icon(icons::CHECK)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        actions.push(HostAction::ResolveProposal {
                            id: pending.proposal.id.clone(),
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
                        actions.push(HostAction::ResolveProposal {
                            id: pending.proposal.id.clone(),
                            accepted: false,
                            applied: false,
                        });
                    }
                    if let Some(showing_current) = toggle {
                        let label = if *showing_current {
                            "Ver mudanças"
                        } else {
                            "Ver nota atual"
                        };
                        if widgets::Button::plain(label).small().show(ui).clicked() {
                            *showing_current = !*showing_current;
                        }
                    }
                },
            );
        });
}

fn line_row(ui: &mut Ui, text: &str, sign: &str, fg: Color32, bg: Option<Color32>, strike: bool) {
    let palette = Palette::of(ui.ctx());
    let frame = Frame::new()
        .fill(bg.unwrap_or(Color32::TRANSPARENT))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(6, 1));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(sign).font(theme::mono(12.5)).color(palette.text_tertiary));
            let mut rich = RichText::new(if text.is_empty() { " " } else { text })
                .font(theme::regular(14.0))
                .color(fg);
            if strike {
                rich = rich.strikethrough();
            }
            ui.add(egui::Label::new(rich).wrap());
        });
    });
}

pub fn diff(ui: &mut Ui, current: &str, proposed: &str) {
    let palette = Palette::of(ui.ctx());
    let lines = diff_lines(current, proposed);
    let changed: Vec<bool> = lines.iter().map(|l| !matches!(l, DiffLine::Same(_))).collect();
    let near_change = |index: usize| {
        let start = index.saturating_sub(CONTEXT);
        let end = (index + CONTEXT + 1).min(changed.len());
        changed[start..end].iter().any(|c| *c)
    };
    let added = changed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| matches!(l, DiffLine::Added(_)))
        .count();
    let removed = changed
        .iter()
        .zip(&lines)
        .filter(|(_, l)| matches!(l, DiffLine::Removed(_)))
        .count();
    ui.horizontal(|ui| {
        widgets::chip(ui, &format!("+{added}"), palette.green, palette.soft(palette.green));
        widgets::chip(ui, &format!("−{removed}"), palette.red, palette.red_soft);
    });
    ui.add_space(6.0);
    ScrollArea::vertical()
        .id_salt("proposal-diff")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut hidden = 0usize;
            for (index, line) in lines.iter().enumerate() {
                if !near_change(index) {
                    hidden += 1;
                    continue;
                }
                if hidden > 0 {
                    ui.label(
                        RichText::new(format!("··· {hidden} linhas iguais"))
                            .font(theme::regular(11.5))
                            .color(palette.text_tertiary),
                    );
                    hidden = 0;
                }
                match line {
                    DiffLine::Same(text) => line_row(ui, text, " ", palette.text_secondary, None, false),
                    DiffLine::Added(text) => {
                        line_row(ui, text, "+", palette.text, Some(palette.soft(palette.green)), false)
                    }
                    DiffLine::Removed(text) => {
                        line_row(ui, text, "−", palette.text_secondary, Some(palette.red_soft), true)
                    }
                }
            }
            if hidden > 0 {
                ui.label(
                    RichText::new(format!("··· {hidden} linhas iguais"))
                        .font(theme::regular(11.5))
                        .color(palette.text_tertiary),
                );
            }
            ui.add_space(20.0);
        });
}

pub fn note(ui: &mut Ui, pending: &PendingProposal, current: &str, actions: &mut Vec<HostAction>) -> bool {
    let id = Id::unique(("proposal-showing-current", &pending.proposal.id));
    let mut showing_current = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    header(ui, pending, actions, Some(&mut showing_current));
    ui.ctx().data_mut(|d| d.insert_temp(id, showing_current));
    ui.add_space(8.0);
    if showing_current {
        return true;
    }
    ui.with_layout(Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(vec2(ui.available_width(), 0.0));
        diff(ui, current, &pending.proposal.content);
    });
    false
}
