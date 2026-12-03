use std::time::Instant;

use chrono::NaiveDate;
use egui::{Align, Align2, Color32, CursorIcon, Layout, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use sooth_api::theme::{self, Palette};
use sooth_api::{icons, widgets};
use sooth_vault::Task;

use crate::app::{App, Home};
use crate::i18n::{t, tf, tn};
use crate::markdown::render::{self, Env};
use crate::plugins::HostAction;
use crate::services::briefing::{self, Status};
use crate::services::connections;

#[derive(Default)]
pub struct BriefingUi {
    pub seen: bool,
    checked: Option<(String, NaiveDate)>,
    born: Option<Instant>,
    viewing: Option<NaiveDate>,
}

fn today() -> NaiveDate {
    chrono::Local::now().date_naive()
}

pub fn available(app: &App) -> bool {
    app.vault.is_some() && briefing::supported(&app.settings.assistant_agent)
}

pub fn generate(app: &mut App, ctx: &egui::Context) {
    let Some(vault) = app.vault.as_ref() else {
        return;
    };
    let date = today();
    let servers = connections::active_servers(&vault.root, &app.settings.mcp_servers);
    let daily_today = vault.daily_note_path(date);
    let daily_yesterday = vault.daily_note_path(date - chrono::Duration::days(1));
    let prompt = briefing::prompt(date, &daily_today, &daily_yesterday, &servers);
    let root = vault.root.clone();
    let agent = app.settings.assistant_agent.clone();
    app.briefing.start(&agent, &root, servers, prompt, date, ctx.clone());
    app.briefing_ui.seen = app.home == Some(Home::Today);
}

pub fn tick(app: &mut App, ctx: &egui::Context) {
    let born = *app.briefing_ui.born.get_or_insert_with(Instant::now);
    if !app.settings.briefing || !available(app) {
        return;
    }
    let Some(root) = app.vault.as_ref().map(|v| v.root.to_string_lossy().to_string()) else {
        return;
    };
    let key = (root.clone(), today());
    if app.briefing_ui.checked.as_ref() == Some(&key) {
        return;
    }
    app.briefing_ui.checked = Some(key);
    app.briefing_ui.seen = false;
    app.briefing_ui.viewing = None;
    if !app.briefing.load_cached(std::path::Path::new(&root), today()) {
        generate(app, ctx);
    }
    let first_today = app.settings.briefing_dismissed != today().to_string();
    if first_today && born.elapsed().as_secs() < 20 {
        app.home = Some(Home::Today);
        app.settings.briefing_dismissed = today().to_string();
        app.save_settings();
    }
}

pub fn has_news(app: &App) -> bool {
    !app.briefing_ui.seen && app.home != Some(Home::Today) && matches!(app.briefing.status(), Status::Ready { .. })
}

pub fn toggle(app: &mut App) {
    if app.home == Some(Home::Today) {
        app.home = None;
    } else {
        app.home = Some(Home::Today);
    }
}

fn greeting() -> &'static str {
    match chrono::Timelike::hour(&chrono::Local::now()) {
        5..=11 => t("briefing.good_morning"),
        12..=17 => t("briefing.good_afternoon"),
        _ => t("briefing.good_evening"),
    }
}

fn long_date(date: NaiveDate) -> String {
    tf(
        "briefing.long_date",
        &[
            ("weekday", &briefing::weekday_name(date)),
            ("day", &chrono::Datelike::day(&date)),
            ("month", &briefing::month_name(date)),
        ],
    )
}

fn note_name(path: &str) -> String {
    sooth_vault::stem_of(path).to_string()
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let palette = Palette::of(ui.ctx());
    let ctx = ui.ctx().clone();
    let Some(vault_root) = app.vault.as_ref().map(|v| v.root.clone()) else {
        widgets::empty_state(
            ui,
            icons::SUN,
            t("briefing.no_vault_title"),
            t("briefing.no_vault_hint"),
        );
        return;
    };
    let date = today();
    let viewing = app.briefing_ui.viewing.filter(|d| *d != date);
    let status = app.briefing.status();
    if viewing.is_none() && matches!(status, Status::Ready { .. }) {
        app.briefing_ui.seen = true;
    }
    let agent_name = connections::agent(&app.settings.assistant_agent)
        .map(|a| a.label())
        .unwrap_or(t("briefing.assistant_fallback"));
    let mut refresh = false;
    let mut discuss: Option<String> = None;
    let mut open_daily = false;
    let mut choose_agent = false;
    let mut act: Option<String> = None;
    let mut view_date: Option<Option<NaiveDate>> = None;
    let tasks = app.vault.as_ref().map(|v| v.tasks(false)).unwrap_or_default();
    let recent: Vec<String> = app
        .vault
        .as_ref()
        .map(|v| {
            v.recent_files(40)
                .into_iter()
                .filter(|p| p.ends_with(".md"))
                .take(8)
                .collect()
        })
        .unwrap_or_default();
    ScrollArea::vertical()
        .id_salt("today-page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width().min(860.0);
            let margin = ((ui.available_width() - width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(margin);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(28.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new(greeting())
                                    .font(theme::bold(28.0))
                                    .extra_letter_spacing(-0.7)
                                    .color(palette.text),
                            );
                            ui.label(
                                RichText::new(long_date(date))
                                    .font(theme::regular(14.0))
                                    .color(palette.text_secondary),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::Button::new(t("briefing.daily_note"))
                                .icon(icons::CALENDAR_DOT)
                                .small()
                                .show(ui)
                                .clicked()
                            {
                                open_daily = true;
                            }
                        });
                    });
                    ui.add_space(18.0);
                    let suggestions = summary_card(
                        ui,
                        app,
                        &status,
                        viewing,
                        agent_name,
                        &mut refresh,
                        &mut discuss,
                        &mut choose_agent,
                    );
                    ui.add_space(18.0);
                    if !suggestions.is_empty() {
                        suggestions_card(ui, app, &suggestions, &mut act);
                        ui.add_space(18.0);
                    }
                    let columns = width > 640.0;
                    let column_width = if columns { (width - 16.0) / 2.0 } else { width };
                    if columns {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            ui.vertical(|ui| {
                                ui.set_width(column_width);
                                tasks_card(ui, &tasks, date, &mut app.actions);
                            });
                            ui.vertical(|ui| {
                                ui.set_width(column_width);
                                recent_card(ui, &recent, &mut app.actions);
                                ui.add_space(16.0);
                                history_card(ui, &vault_root, date, viewing, &mut view_date);
                            });
                        });
                    } else {
                        tasks_card(ui, &tasks, date, &mut app.actions);
                        ui.add_space(16.0);
                        recent_card(ui, &recent, &mut app.actions);
                        ui.add_space(16.0);
                        history_card(ui, &vault_root, date, viewing, &mut view_date);
                    }
                    ui.add_space(30.0);
                });
            });
        });
    if refresh {
        app.briefing_ui.viewing = None;
        generate(app, &ctx);
    }
    if let Some(choice) = view_date {
        app.briefing_ui.viewing = choice;
    }
    if open_daily {
        commands_run(app, &ctx, "daily");
    }
    if choose_agent {
        app.home = Some(Home::Assistant);
        app.assistant.picking = true;
    }
    if let Some(suggestion) = act {
        app.home = Some(Home::Assistant);
        app.assistant.pending_paste = Some(tf("briefing.act_on_suggestion", &[("suggestion", &suggestion)]));
    }
    if let Some(text) = discuss {
        app.home = Some(Home::Assistant);
        app.assistant.pending_paste = Some(tf("briefing.discuss_summary", &[("text", &text)]));
    }
}

fn commands_run(app: &mut App, ctx: &egui::Context, id: &str) {
    crate::commands::run(app, ctx, id);
}

fn card<R>(ui: &mut Ui, icon: &str, title: &str, accent: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let palette = Palette::of(ui.ctx());
    widgets::group(ui, |ui| {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (badge, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
            ui.painter().rect_filled(badge, 8, accent.gamma_multiply(0.14));
            ui.painter().text(
                badge.center(),
                Align2::CENTER_CENTER,
                icon,
                theme::icon_fill(13.5),
                accent,
            );
            ui.label(RichText::new(title).font(theme::semibold(14.0)).color(palette.text));
        });
        ui.add_space(8.0);
        let result = add(ui);
        ui.add_space(12.0);
        result
    })
}

#[allow(clippy::too_many_arguments)]
fn summary_card(
    ui: &mut Ui,
    app: &mut App,
    status: &Status,
    viewing: Option<NaiveDate>,
    agent_name: &str,
    refresh: &mut bool,
    discuss: &mut Option<String>,
    choose_agent: &mut bool,
) -> Vec<String> {
    let palette = Palette::of(ui.ctx());
    let root = app.vault.as_ref().map(|v| v.root.clone()).unwrap_or_default();
    let title = match viewing {
        Some(date) => tf("briefing.summary_of", &[("date", &long_date(date))]),
        None => t("briefing.summary").to_string(),
    };
    card(ui, icons::SUN, &title, palette.orange, |ui| {
        let mut suggestions = Vec::new();
        if !available(app) {
            ui.label(
                RichText::new(t("briefing.needs_assistant"))
                    .font(theme::regular(13.5))
                    .color(palette.text_secondary),
            );
            ui.add_space(8.0);
            if widgets::Button::primary(t("briefing.choose_assistant"))
                .icon(icons::SPARKLE)
                .small()
                .show(ui)
                .clicked()
            {
                *choose_agent = true;
            }
            return suggestions;
        }
        let shown: Option<(String, Option<chrono::DateTime<chrono::Local>>)> = match (viewing, status) {
            (Some(date), _) => briefing::load(&root, date),
            (None, Status::Ready { text, date }) => {
                Some((text.clone(), briefing::load(&root, *date).and_then(|(_, time)| time)))
            }
            _ => None,
        };
        match (shown, status) {
            (Some((text, time)), _) => {
                let (summary, found) = briefing::split_suggestions(&text);
                suggestions = found;
                if let Some(vault) = app.vault.as_ref() {
                    let mut env = Env {
                        vault,
                        media: &mut app.media,
                        actions: &mut app.actions,
                        plugins: None,
                        source: "",
                        depth: 1,
                        font_size: 15.0,
                        dark: app.dark,
                        line_marks: None,
                        find: "",
                    };
                    render::render(ui, &summary, &mut env, 0);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if widgets::Button::primary(t("briefing.discuss"))
                        .icon(icons::CHAT_CIRCLE_DOTS)
                        .small()
                        .show(ui)
                        .clicked()
                    {
                        *discuss = Some(text.clone());
                    }
                    if viewing.is_none()
                        && !matches!(status, Status::Running { .. })
                        && widgets::Button::new(t("briefing.regenerate"))
                            .icon(icons::ARROW_CLOCKWISE)
                            .small()
                            .show(ui)
                            .clicked()
                    {
                        *refresh = true;
                    }
                    let footer = match time {
                        Some(time) => tf(
                            "briefing.by_agent_at",
                            &[
                                ("agent", &agent_name),
                                ("time", &time.format(t("briefing.time_format"))),
                            ],
                        ),
                        None => tf("briefing.by_agent", &[("agent", &agent_name)]),
                    };
                    ui.label(
                        RichText::new(footer)
                            .font(theme::regular(11.5))
                            .color(palette.text_tertiary),
                    );
                });
            }
            (None, Status::Failed(error)) => {
                ui.label(
                    RichText::new(tf("briefing.failed", &[("error", &error)]))
                        .font(theme::regular(13.0))
                        .color(palette.red),
                );
                ui.add_space(8.0);
                if widgets::Button::new(t("briefing.retry"))
                    .icon(icons::ARROW_CLOCKWISE)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    *refresh = true;
                }
            }
            (None, Status::Idle) => {
                ui.label(
                    RichText::new(tf("briefing.idle", &[("agent", &agent_name)]))
                        .font(theme::regular(13.5))
                        .color(palette.text_secondary),
                );
                ui.add_space(8.0);
                if widgets::Button::primary(t("briefing.prepare"))
                    .icon(icons::SUN)
                    .small()
                    .show(ui)
                    .clicked()
                {
                    *refresh = true;
                }
            }
            (None, _) => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(15.0).color(palette.text_tertiary));
                    let seconds = app.briefing.elapsed().map(|d| d.as_secs()).unwrap_or(0);
                    ui.label(
                        RichText::new(tf("briefing.running", &[("agent", &agent_name), ("seconds", &seconds)]))
                            .font(theme::regular(13.5))
                            .color(palette.text_secondary),
                    );
                });
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
            }
        }
        suggestions
    })
}

fn suggestions_card(ui: &mut Ui, app: &mut App, suggestions: &[String], act: &mut Option<String>) {
    let palette = Palette::of(ui.ctx());
    card(
        ui,
        icons::LIGHTNING,
        t("briefing.suggestions_title"),
        palette.green,
        |ui| {
            for (index, suggestion) in suggestions.iter().enumerate() {
                if index > 0 {
                    widgets::separator(ui);
                }
                ui.add_space(4.0);
                let width = ui.available_width();
                let button_width = ui
                    .painter()
                    .layout_no_wrap(
                        t("briefing.do_with_assistant").into(),
                        theme::medium(12.5),
                        palette.text,
                    )
                    .size()
                    .x
                    + 56.0;
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(width - button_width - 12.0);
                        ui.set_max_width(width - button_width - 12.0);
                        if let Some(vault) = app.vault.as_ref() {
                            let mut env = Env {
                                vault,
                                media: &mut app.media,
                                actions: &mut app.actions,
                                plugins: None,
                                source: "",
                                depth: 1,
                                font_size: 14.0,
                                dark: app.dark,
                                line_marks: None,
                                find: "",
                            };
                            render::render(ui, suggestion, &mut env, 0);
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if widgets::Button::new(t("briefing.do_with_assistant"))
                            .icon(icons::SPARKLE)
                            .small()
                            .show(ui)
                            .clicked()
                        {
                            *act = Some(suggestion.clone());
                        }
                    });
                });
                ui.add_space(4.0);
            }
        },
    );
}

fn task_row(ui: &mut Ui, task: &Task, badge: Option<(String, Color32)>, actions: &mut Vec<HostAction>) {
    let palette = Palette::of(ui.ctx());
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 7, palette.fill);
    }
    let check = egui::Rect::from_center_size(pos2(rect.min.x + 14.0, rect.center().y), vec2(15.0, 15.0));
    let check_hovered = ui.rect_contains_pointer(check.expand(4.0));
    ui.painter().rect_stroke(
        check,
        4,
        egui::Stroke::new(
            1.3,
            if check_hovered {
                palette.accent
            } else {
                palette.text_tertiary
            },
        ),
        egui::StrokeKind::Inside,
    );
    if check_hovered {
        ui.painter().text(
            check.center(),
            Align2::CENTER_CENTER,
            icons::CHECK,
            theme::regular(11.0),
            palette.accent,
        );
    }
    let mut right = rect.max.x - 8.0;
    if let Some((label, color)) = badge {
        let galley = ui.painter().layout_no_wrap(label, theme::medium(11.0), color);
        let chip = egui::Rect::from_min_size(
            pos2(right - galley.size().x - 12.0, rect.center().y - 9.0),
            vec2(galley.size().x + 12.0, 18.0),
        );
        ui.painter().rect_filled(chip, 9, color.gamma_multiply(0.13));
        ui.painter().galley(
            pos2(chip.min.x + 6.0, chip.center().y - galley.size().y / 2.0),
            galley,
            color,
        );
        right = chip.min.x - 8.0;
    }
    let mut job = egui::text::LayoutJob::default();
    job.append(
        &task.text,
        0.0,
        egui::TextFormat::simple(theme::regular(13.0), palette.text),
    );
    job.append(
        &note_name(&task.path),
        8.0,
        egui::TextFormat::simple(theme::regular(11.5), palette.text_tertiary),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - rect.min.x - 32.0);
    let galley = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(rect.min.x + 30.0, rect.center().y - galley.size().y / 2.0),
        galley,
        palette.text,
    );
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(&task.path);
    if response.clicked() {
        if check_hovered {
            actions.push(HostAction::ToggleTask {
                path: task.path.clone(),
                line: task.line,
            });
        } else {
            actions.push(HostAction::Open {
                path: task.path.clone(),
                new_tab: false,
            });
        }
    }
}

fn tasks_card(ui: &mut Ui, tasks: &[Task], date: NaiveDate, actions: &mut Vec<HostAction>) {
    let palette = Palette::of(ui.ctx());
    let mut overdue: Vec<&Task> = tasks.iter().filter(|t| t.due.is_some_and(|d| d < date)).collect();
    let due_today: Vec<&Task> = tasks.iter().filter(|t| t.due == Some(date)).collect();
    let mut upcoming: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.due.is_some_and(|d| d > date && d <= date + chrono::Duration::days(7)))
        .collect();
    overdue.sort_by_key(|t| t.due);
    upcoming.sort_by_key(|t| t.due);
    let undated = tasks.iter().filter(|t| t.due.is_none()).count();
    card(ui, icons::CHECK_CIRCLE, t("briefing.tasks"), palette.accent, |ui| {
        if overdue.is_empty() && due_today.is_empty() && upcoming.is_empty() {
            ui.label(
                RichText::new(t("briefing.no_tasks"))
                    .font(theme::regular(13.0))
                    .color(palette.text_secondary),
            );
        }
        let mut section = |ui: &mut Ui, title: &str, list: &[&Task], color: Color32, show_date: bool| {
            if list.is_empty() {
                return;
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("{title} · {}", list.len()))
                    .font(theme::medium(12.0))
                    .color(color),
            );
            ui.add_space(2.0);
            for task in list.iter().take(10) {
                let badge = show_date.then(|| {
                    let due = task.due.unwrap_or(date);
                    let label = if due == date + chrono::Duration::days(1) {
                        t("briefing.tomorrow").to_string()
                    } else {
                        due.format(t("briefing.short_date_format")).to_string()
                    };
                    (label, color)
                });
                task_row(ui, task, badge, actions);
            }
            if list.len() > 10 {
                ui.label(
                    RichText::new(tf("briefing.and_more", &[("count", &(list.len() - 10))]))
                        .font(theme::regular(12.0))
                        .color(palette.text_tertiary),
                );
            }
        };
        section(ui, t("briefing.overdue"), &overdue, palette.red, true);
        section(ui, t("briefing.due_today"), &due_today, palette.accent, false);
        section(ui, t("briefing.next_7_days"), &upcoming, palette.text_secondary, true);
        if undated > 0 {
            ui.add_space(6.0);
            ui.label(
                RichText::new(tn("briefing.undated_tasks", undated as u64, &[]))
                    .font(theme::regular(11.5))
                    .color(palette.text_tertiary),
            );
        }
    });
}

fn recent_card(ui: &mut Ui, recent: &[String], actions: &mut Vec<HostAction>) {
    let palette = Palette::of(ui.ctx());
    card(ui, icons::CLOCK, t("briefing.recent"), palette.purple, |ui| {
        if recent.is_empty() {
            ui.label(
                RichText::new(t("briefing.no_notes"))
                    .font(theme::regular(13.0))
                    .color(palette.text_secondary),
            );
        }
        for path in recent {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(rect, 7, palette.fill);
            }
            ui.painter().text(
                pos2(rect.min.x + 12.0, rect.center().y),
                Align2::CENTER_CENTER,
                icons::FILE_TEXT,
                theme::regular(13.0),
                palette.text_tertiary,
            );
            let mut job = egui::text::LayoutJob::default();
            job.append(
                &note_name(path),
                0.0,
                egui::TextFormat::simple(theme::regular(13.0), palette.text),
            );
            if let Some((folder, _)) = path.rsplit_once('/') {
                job.append(
                    folder,
                    8.0,
                    egui::TextFormat::simple(theme::regular(11.5), palette.text_tertiary),
                );
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 34.0);
            let galley = ui.painter().layout_job(job);
            ui.painter().galley(
                pos2(rect.min.x + 26.0, rect.center().y - galley.size().y / 2.0),
                galley,
                palette.text,
            );
            if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                actions.push(HostAction::Open {
                    path: path.clone(),
                    new_tab: false,
                });
            }
        }
    });
}

fn history_card(
    ui: &mut Ui,
    vault_root: &std::path::Path,
    date: NaiveDate,
    viewing: Option<NaiveDate>,
    choice: &mut Option<Option<NaiveDate>>,
) {
    let palette = Palette::of(ui.ctx());
    let days: Vec<NaiveDate> = briefing::history(vault_root, 15)
        .into_iter()
        .filter(|d| *d != date)
        .take(7)
        .collect();
    if days.is_empty() && viewing.is_none() {
        return;
    }
    card(
        ui,
        icons::CALENDAR_DOT,
        t("briefing.previous_days"),
        palette.green,
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                if viewing.is_some() && pill(ui, t("briefing.today"), false) {
                    *choice = Some(None);
                }
                for day in days {
                    let short: String = briefing::weekday_name(day).chars().take(3).collect();
                    let label = tf(
                        "briefing.history_day",
                        &[
                            ("weekday", &short),
                            ("date", &day.format(t("briefing.short_date_format"))),
                        ],
                    );
                    if pill(ui, &label, viewing == Some(day)) {
                        *choice = Some(Some(day));
                    }
                }
            });
        },
    );
}

fn pill(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let palette = Palette::of(ui.ctx());
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        theme::medium(12.0),
        if selected {
            palette.accent
        } else {
            palette.text_secondary
        },
    );
    let (rect, response) = ui.allocate_exact_size(galley.size() + vec2(20.0, 10.0), Sense::click());
    let fill = if selected {
        palette.accent_soft
    } else if response.hovered() {
        palette.fill_strong
    } else {
        palette.fill
    };
    ui.painter().rect_filled(rect, 12, fill);
    ui.painter().galley(rect.min + vec2(10.0, 5.0), galley, palette.text);
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
