use egui::{Key, Modifiers};
use sooth_api::{CommandContext, icons};

use crate::app::{App, LeftPanel, RightPanel};
use crate::editor::Mode;
use crate::services::sync::Operation;
use crate::views::{dialogs, palette};
use crate::workspace::TabKind;

pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub keys: Option<(Modifiers, Key)>,
}

const CMD: Modifiers = Modifiers::COMMAND;
const CMD_SHIFT: Modifiers = Modifiers {
    alt: false,
    ctrl: false,
    shift: true,
    mac_cmd: false,
    command: true,
};
const ALT: Modifiers = Modifiers::ALT;

pub const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "palette",
        name: "Abrir paleta de comandos",
        icon: icons::COMMAND,
        keys: Some((CMD, Key::P)),
    },
    Builtin {
        id: "switcher",
        name: "Troca rápida: abrir arquivo",
        icon: icons::MAGNIFYING_GLASS,
        keys: Some((CMD, Key::O)),
    },
    Builtin {
        id: "new-note",
        name: "Nova nota",
        icon: icons::NOTE_PENCIL,
        keys: Some((CMD, Key::N)),
    },
    Builtin {
        id: "new-unique",
        name: "Nova nota única (Zettelkasten)",
        icon: icons::NOTE,
        keys: None,
    },
    Builtin {
        id: "new-folder",
        name: "Nova pasta",
        icon: icons::FOLDER_PLUS,
        keys: None,
    },
    Builtin {
        id: "daily",
        name: "Abrir nota diária de hoje",
        icon: icons::CALENDAR_DOT,
        keys: Some((CMD_SHIFT, Key::D)),
    },
    Builtin {
        id: "daily-prev",
        name: "Nota diária anterior",
        icon: icons::CARET_LEFT,
        keys: None,
    },
    Builtin {
        id: "daily-next",
        name: "Próxima nota diária",
        icon: icons::CARET_RIGHT,
        keys: None,
    },
    Builtin {
        id: "organize-dated-notes",
        name: "Organizar notas do dia e reuniões em pastas por data",
        icon: icons::FOLDER_OPEN,
        keys: None,
    },
    Builtin {
        id: "search",
        name: "Buscar em todas as notas",
        icon: icons::MAGNIFYING_GLASS,
        keys: Some((CMD_SHIFT, Key::F)),
    },
    Builtin {
        id: "find",
        name: "Buscar e substituir na nota",
        icon: icons::MAGNIFYING_GLASS,
        keys: Some((CMD, Key::F)),
    },
    Builtin {
        id: "toggle-mode",
        name: "Alternar edição e leitura",
        icon: icons::BOOK_OPEN,
        keys: Some((CMD, Key::E)),
    },
    Builtin {
        id: "split-mode",
        name: "Editar com prévia ao lado",
        icon: icons::COLUMNS,
        keys: None,
    },
    Builtin {
        id: "save",
        name: "Salvar",
        icon: icons::FLOPPY_DISK,
        keys: Some((CMD, Key::S)),
    },
    Builtin {
        id: "close-tab",
        name: "Fechar aba",
        icon: icons::X,
        keys: Some((CMD, Key::W)),
    },
    Builtin {
        id: "reopen-tab",
        name: "Reabrir aba fechada",
        icon: icons::ARROW_COUNTER_CLOCKWISE,
        keys: Some((CMD_SHIFT, Key::T)),
    },
    Builtin {
        id: "next-tab",
        name: "Próxima aba",
        icon: icons::ARROW_RIGHT,
        keys: Some((Modifiers::CTRL, Key::Tab)),
    },
    Builtin {
        id: "back",
        name: "Voltar",
        icon: icons::ARROW_LEFT,
        keys: Some((ALT, Key::ArrowLeft)),
    },
    Builtin {
        id: "forward",
        name: "Avançar",
        icon: icons::ARROW_RIGHT,
        keys: Some((ALT, Key::ArrowRight)),
    },
    Builtin {
        id: "assistant",
        name: "Abrir o assistente",
        icon: icons::SPARKLE,
        keys: Some((CMD_SHIFT, Key::A)),
    },
    Builtin {
        id: "export-pdf",
        name: "Exportar a nota como PDF",
        icon: icons::FILE_PDF,
        keys: None,
    },
    Builtin {
        id: "refresh-vault",
        name: "Atualizar os arquivos do cofre (recarregar do disco)",
        icon: icons::ARROW_CLOCKWISE,
        keys: None,
    },
    Builtin {
        id: "briefing",
        name: "Seu dia: resumo do que está previsto para hoje",
        icon: icons::SUN,
        keys: None,
    },
    Builtin {
        id: "connections",
        name: "Gerenciar conexões do assistente",
        icon: icons::PLUGS_CONNECTED,
        keys: None,
    },
    Builtin {
        id: "mention-note",
        name: "Citar a nota aberta no assistente",
        icon: icons::AT,
        keys: None,
    },
    Builtin {
        id: "graph",
        name: "Abrir grafo",
        icon: icons::GRAPH,
        keys: Some((CMD, Key::G)),
    },
    Builtin {
        id: "recordings",
        name: "Abrir gravações",
        icon: icons::WAVEFORM,
        keys: None,
    },
    Builtin {
        id: "settings",
        name: "Abrir ajustes",
        icon: icons::GEAR_SIX,
        keys: Some((CMD, Key::Comma)),
    },
    Builtin {
        id: "record",
        name: "Iniciar ou parar gravação",
        icon: icons::RECORD,
        keys: Some((CMD_SHIFT, Key::R)),
    },
    Builtin {
        id: "marker",
        name: "Adicionar marcador na gravação",
        icon: icons::FLAG,
        keys: Some((CMD_SHIFT, Key::K)),
    },
    Builtin {
        id: "import-legacy",
        name: "Importar da aplicação legada",
        icon: icons::DOWNLOAD_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "transcribe-note",
        name: "Transcrever gravações desta nota",
        icon: icons::TEXT_ALIGN_LEFT,
        keys: None,
    },
    Builtin {
        id: "sync",
        name: "Git: sincronizar (commit, pull e push)",
        icon: icons::ARROWS_CLOCKWISE,
        keys: Some((CMD_SHIFT, Key::S)),
    },
    Builtin {
        id: "commit",
        name: "Git: commit de tudo",
        icon: icons::GIT_COMMIT,
        keys: Some((CMD_SHIFT, Key::M)),
    },
    Builtin {
        id: "pull",
        name: "Git: pull",
        icon: icons::CLOUD_ARROW_DOWN,
        keys: None,
    },
    Builtin {
        id: "push",
        name: "Git: push",
        icon: icons::CLOUD_ARROW_UP,
        keys: Some((CMD_SHIFT, Key::P)),
    },
    Builtin {
        id: "git-panel",
        name: "Git: abrir controle de versão",
        icon: icons::GIT_BRANCH,
        keys: None,
    },
    Builtin {
        id: "history",
        name: "Git: histórico da nota",
        icon: icons::CLOCK,
        keys: None,
    },
    Builtin {
        id: "bookmark",
        name: "Favoritar ou desfavoritar nota",
        icon: icons::BOOKMARK_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "rename",
        name: "Renomear arquivo",
        icon: icons::PENCIL_SIMPLE,
        keys: Some((Modifiers::NONE, Key::F2)),
    },
    Builtin {
        id: "move",
        name: "Mover arquivo para outra pasta",
        icon: icons::FOLDER_OPEN,
        keys: None,
    },
    Builtin {
        id: "delete",
        name: "Apagar arquivo",
        icon: icons::TRASH,
        keys: None,
    },
    Builtin {
        id: "template",
        name: "Inserir modelo",
        icon: icons::STACK,
        keys: Some((ALT, Key::T)),
    },
    Builtin {
        id: "insert-date",
        name: "Inserir data de hoje",
        icon: icons::CALENDAR_BLANK,
        keys: None,
    },
    Builtin {
        id: "insert-time",
        name: "Inserir hora atual",
        icon: icons::CLOCK,
        keys: None,
    },
    Builtin {
        id: "copy-link",
        name: "Copiar link para a nota",
        icon: icons::LINK_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "random",
        name: "Abrir nota aleatória",
        icon: icons::SPARKLE,
        keys: None,
    },
    Builtin {
        id: "toggle-left",
        name: "Mostrar ou ocultar barra lateral esquerda",
        icon: icons::SIDEBAR_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "toggle-right",
        name: "Mostrar ou ocultar barra lateral direita",
        icon: icons::SIDEBAR_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "backlinks",
        name: "Mostrar menções",
        icon: icons::LINK,
        keys: None,
    },
    Builtin {
        id: "outline",
        name: "Mostrar estrutura da nota",
        icon: icons::LIST_BULLETS,
        keys: None,
    },
    Builtin {
        id: "local-graph",
        name: "Mostrar grafo local",
        icon: icons::GRAPH,
        keys: None,
    },
    Builtin {
        id: "tags",
        name: "Mostrar tags",
        icon: icons::HASH,
        keys: None,
    },
    Builtin {
        id: "bookmarks",
        name: "Mostrar favoritos",
        icon: icons::BOOKMARKS_SIMPLE,
        keys: None,
    },
    Builtin {
        id: "files",
        name: "Mostrar arquivos",
        icon: icons::FOLDER,
        keys: None,
    },
    Builtin {
        id: "theme-light",
        name: "Tema claro",
        icon: icons::SUN,
        keys: None,
    },
    Builtin {
        id: "theme-dark",
        name: "Tema escuro",
        icon: icons::MOON,
        keys: None,
    },
    Builtin {
        id: "theme-system",
        name: "Tema do sistema",
        icon: icons::CIRCLE_HALF,
        keys: None,
    },
    Builtin {
        id: "open-vault-folder",
        name: "Abrir pasta do cofre no gerenciador de arquivos",
        icon: icons::FOLDER_OPEN,
        keys: None,
    },
    Builtin {
        id: "switch-vault",
        name: "Trocar de cofre",
        icon: icons::ARCHIVE,
        keys: None,
    },
    Builtin {
        id: "rescan-plugins",
        name: "Procurar plugins novos",
        icon: icons::PUZZLE_PIECE,
        keys: None,
    },
    Builtin {
        id: "zoom-in",
        name: "Aumentar fonte do editor",
        icon: icons::MAGNIFYING_GLASS_PLUS,
        keys: Some((CMD, Key::Equals)),
    },
    Builtin {
        id: "zoom-out",
        name: "Diminuir fonte do editor",
        icon: icons::MAGNIFYING_GLASS_MINUS,
        keys: Some((CMD, Key::Minus)),
    },
];

pub fn shortcut_label(keys: Option<(Modifiers, Key)>) -> String {
    let Some((modifiers, key)) = keys else {
        return String::new();
    };
    let mut parts = Vec::new();
    if modifiers.command || modifiers.ctrl {
        parts.push("Ctrl".to_string());
    }
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    if modifiers.alt {
        parts.push("Alt".to_string());
    }
    let name = match key {
        Key::ArrowLeft => "←".to_string(),
        Key::ArrowRight => "→".to_string(),
        Key::Comma => ",".to_string(),
        Key::Equals => "+".to_string(),
        Key::Minus => "-".to_string(),
        other => other.name().to_string(),
    };
    parts.push(name);
    parts.join("+")
}

pub fn run(app: &mut App, ctx: &egui::Context, id: &str) {
    match id {
        "palette" => app.palette = Some(palette::PaletteState::commands()),
        "switcher" => app.palette = Some(palette::PaletteState::files()),
        "new-note" => {
            app.create_note(None, None, true);
        }
        "new-unique" => {
            let name = chrono::Local::now().format("%Y%m%d%H%M").to_string();
            app.create_note(None, Some(name), true);
        }
        "new-folder" => {
            let parent = app.explorer.selected_folder(app.vault.as_ref());
            app.dialog = Some(dialogs::Dialog::NewFolder {
                parent,
                name: "Nova pasta".into(),
            });
        }
        "daily" => app.open_daily(chrono::Local::now().date_naive()),
        "organize-dated-notes" => app.ask_organize_dated_notes(),
        "daily-prev" | "daily-next" => {
            let base = app
                .active_path()
                .and_then(|p| {
                    let format = app.vault.as_ref()?.daily.format.clone();
                    sooth_vault::moment::parse_date(sooth_vault::stem_of(&p), &format)
                })
                .unwrap_or_else(|| chrono::Local::now().date_naive());
            let step = if id == "daily-next" { 1 } else { -1 };
            app.open_daily(base + chrono::Duration::days(step));
        }
        "search" => {
            app.settings.left_open = true;
            app.left = LeftPanel::Search;
            app.search.focus = true;
        }
        "find" => {
            if let Some(note) = app.active_note() {
                note.find.open = true;
                note.find.focus = true;
                if note.mode == Mode::Reading {
                    note.mode = Mode::Source;
                }
            }
        }
        "toggle-mode" => {
            if let Some(note) = app.active_note() {
                note.mode = if note.mode == Mode::Reading {
                    Mode::Source
                } else {
                    Mode::Reading
                };
                note.focus_editor = note.mode != Mode::Reading;
            }
        }
        "split-mode" => {
            if let Some(note) = app.active_note() {
                note.mode = Mode::Split;
            }
        }
        "save" => {
            app.save_all();
        }
        "close-tab" => {
            if app.home.is_none() {
                let index = app.active;
                app.close_tab(index);
            }
        }
        "reopen-tab" => app.reopen_closed(),
        "next-tab" => {
            if !app.tabs.is_empty() {
                app.active = (app.active + 1) % app.tabs.len();
                app.home = None;
                app.update_destination();
            }
        }
        "back" => app.navigate(false),
        "forward" => app.navigate(true),
        "assistant" => {
            if app.home == Some(crate::app::Home::Assistant) {
                app.home = None;
            } else {
                app.home = Some(crate::app::Home::Assistant);
                app.assistant.focus_next = true;
            }
        }
        "connections" => app.home = Some(crate::app::Home::Connections),
        "briefing" => crate::views::briefing::toggle(app),
        "refresh-vault" => app.refresh_vault(),
        "export-pdf" => match app.active_path() {
            Some(path) => crate::views::export::open(app, &path),
            None => app.error("Abra uma nota para exportar"),
        },
        "mention-note" => {
            crate::views::assistant::mention_active_note(app);
            app.home = Some(crate::app::Home::Assistant);
        }
        "graph" => app.open_special(TabKind::Graph(Box::new(crate::views::graph::GraphState::new(false)))),
        "recordings" => app.open_special(TabKind::Recordings),
        "settings" => app.open_special(TabKind::Settings),
        "record" => {
            let result = app.recording.toggle();
            app.recording_action(result);
        }
        "marker" => app.add_marker(),
        "import-legacy" => crate::views::import::open(app),
        "transcribe-note" => {
            let Some(path) = app.active_path() else {
                return;
            };
            let mut audios: Vec<String> = app
                .vault
                .as_ref()
                .map(|v| {
                    v.outgoing(&path)
                        .into_iter()
                        .filter_map(|(link, resolved)| resolved.filter(|_| link.embed))
                        .filter(|p| sooth_vault::FileKind::of(p) == sooth_vault::FileKind::Audio)
                        .collect()
                })
                .unwrap_or_default();
            let text = app
                .active_note()
                .map(|n| n.text.clone())
                .or_else(|| app.vault.as_ref().and_then(|v| v.read_text(&path).ok()))
                .unwrap_or_default();
            audios.extend(
                sooth_recordings::ids_in(&text)
                    .into_iter()
                    .map(|id| format!("{}{id}", sooth_recordings::LINK_PREFIX)),
            );
            if audios.is_empty() {
                app.notify("Esta nota não tem gravações incorporadas.");
            }
            for audio in audios {
                app.transcribe(&audio);
            }
        }
        "sync" => app.run_sync(Operation::Sync {
            message: None,
            auto: false,
        }),
        "commit" => {
            let message = (!app.sync_ui.message.trim().is_empty()).then(|| app.sync_ui.message.clone());
            app.run_sync(Operation::Commit { message });
        }
        "pull" => app.run_sync(Operation::Pull),
        "push" => app.run_sync(Operation::Push),
        "git-panel" => {
            app.settings.left_open = true;
            app.left = LeftPanel::Git;
            app.refresh_git_status();
        }
        "history" => {
            if let Some(path) = app.active_path() {
                app.open_history(&path);
            }
        }
        "bookmark" => {
            if let Some(path) = app.active_path() {
                app.toggle_bookmark(&path);
            }
        }
        "rename" => {
            if let Some(path) = app.active_path() {
                let name = sooth_vault::name_of(&path).to_string();
                let stem = name.strip_suffix(".md").unwrap_or(&name).to_string();
                app.dialog = Some(dialogs::Dialog::Rename { path, name: stem });
            }
        }
        "move" => {
            if let Some(path) = app.active_path() {
                app.palette = Some(palette::PaletteState::move_file(path));
            }
        }
        "delete" => {
            if let Some(path) = app.active_path() {
                app.dialog = Some(dialogs::Dialog::ConfirmDelete(path));
            }
        }
        "template" => app.palette = Some(palette::PaletteState::templates()),
        "insert-date" | "insert-time" => {
            let text = app.vault.as_ref().map(|v| {
                let format = if id == "insert-date" {
                    v.templates.date_format.clone()
                } else {
                    v.templates.time_format.clone()
                };
                sooth_vault::moment::format(sooth_vault::moment::now(), &format)
            });
            if let Some(text) = text
                && let Some(note) = app.active_note()
            {
                note.pending_insert.push(text);
            }
        }
        "copy-link" => {
            if let (Some(path), Some(vault)) = (app.active_path(), &app.vault) {
                ctx.copy_text(vault.make_link(&path, "", "", "", false));
                app.notify("Link copiado");
            }
        }
        "random" => {
            let pick = app.vault.as_ref().and_then(|v| {
                let notes = v.notes_sorted();
                if notes.is_empty() {
                    return None;
                }
                let seed = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_nanos() as usize)
                    .unwrap_or(0);
                Some(notes[seed % notes.len()].clone())
            });
            if let Some(path) = pick {
                app.open_path(&path, false);
            }
        }
        "toggle-left" => {
            app.settings.left_open = !app.settings.left_open;
            app.save_settings();
        }
        "toggle-right" => {
            app.settings.right_open = !app.settings.right_open;
            app.save_settings();
        }
        "backlinks" | "outline" | "local-graph" => {
            app.settings.right_open = true;
            app.right = match id {
                "backlinks" => RightPanel::Backlinks,
                "outline" => RightPanel::Outline,
                _ => RightPanel::Graph,
            };
        }
        "tags" | "bookmarks" | "files" => {
            app.settings.left_open = true;
            app.left = match id {
                "tags" => LeftPanel::Tags,
                "bookmarks" => LeftPanel::Bookmarks,
                _ => LeftPanel::Files,
            };
        }
        "theme-light" => app.set_theme(ctx, "light"),
        "theme-dark" => app.set_theme(ctx, "dark"),
        "theme-system" => app.set_theme(ctx, "system"),
        "open-vault-folder" => {
            if let Some(vault) = &app.vault {
                crate::media::open_external(&vault.root);
            }
        }
        "switch-vault" => {
            app.close_vault();
        }
        "rescan-plugins" => {
            let dirs = app.settings.plugin_search_dirs();
            let before = app.plugins.plugins.len();
            app.plugins.errors.clear();
            app.plugins.discover(&dirs, &app.settings.disabled_plugins);
            app.with_plugin_context(|plugins, cx| plugins.ensure_loaded(cx));
            let added = app.plugins.plugins.len() - before;
            app.notify(format!("{added} plugin(s) novo(s) carregado(s)"));
        }
        "zoom-in" => {
            app.settings.editor_font_size = (app.settings.editor_font_size + 1.0).min(28.0);
            app.save_settings();
        }
        "zoom-out" => {
            app.settings.editor_font_size = (app.settings.editor_font_size - 1.0).max(10.0);
            app.save_settings();
        }
        _ => {}
    }
}

pub fn run_plugin(app: &mut App, plugin: usize, id: &str) {
    if run_in_active_view(app, plugin, id) {
        return;
    }
    let file = app.active_path().map(std::path::PathBuf::from);
    let folder = app
        .explorer
        .selected_folder(app.vault.as_ref())
        .filter(|f| !f.is_empty())
        .map(std::path::PathBuf::from);
    app.run_command(plugin, id, CommandContext { folder, file });
}

fn run_in_active_view(app: &mut App, plugin: usize, id: &str) -> bool {
    let index = app.active;
    let plugin_id = app
        .plugins
        .plugins
        .get(plugin)
        .map(|p| p.manifest.id.clone())
        .unwrap_or_default();
    let App {
        tabs,
        vault,
        media,
        actions,
        dark,
        ..
    } = app;
    let Some(vault) = vault.as_ref() else {
        return false;
    };
    let Some(TabKind::Plugin {
        path,
        plugin: owner,
        view: Some(view),
        ..
    }) = tabs.get_mut(index).map(|t| &mut t.kind)
    else {
        return false;
    };
    if *owner != plugin {
        return false;
    }
    let mut cx = crate::plugins::Context {
        vault,
        media,
        actions,
        active_file: Some(path.clone()),
        has_editor: false,
        dark: *dark,
    };
    let mut bridge = crate::plugins::Bridge { cx: &mut cx, plugin_id };
    view.command(id, &mut bridge)
}

pub fn handle_shortcuts(app: &mut App, ctx: &egui::Context) {
    if app.palette.is_some() || app.dialog.is_some() {
        return;
    }
    let terminal_focused = ctx.memory(|m| m.has_focus(crate::views::terminal::terminal_id()));
    let mut ordered: Vec<&Builtin> = BUILTINS.iter().filter(|b| b.keys.is_some()).collect();
    ordered.sort_by_key(|b| {
        let (modifiers, _) = b.keys.unwrap_or((Modifiers::NONE, Key::Escape));
        std::cmp::Reverse(usize::from(modifiers.shift) + usize::from(modifiers.alt))
    });
    for builtin in ordered {
        let Some((modifiers, key)) = builtin.keys else {
            continue;
        };
        if terminal_focused && !(modifiers.shift && modifiers.command) {
            continue;
        }
        if ctx.input_mut(|i| i.consume_key(modifiers, key)) {
            if builtin.id == "rename" && ctx.memory(|m| m.focused().is_some()) {
                continue;
            }
            run(app, ctx, builtin.id);
            return;
        }
    }
    if terminal_focused {
        return;
    }
    for index in 0..9usize {
        let key = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ][index];
        if ctx.input_mut(|i| i.consume_key(CMD, key)) {
            app.home = None;
            if index == 8 {
                app.active = app.tabs.len().saturating_sub(1);
            } else if index < app.tabs.len() {
                app.active = index;
            }
            app.update_destination();
            return;
        }
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab)) && !app.tabs.is_empty() {
        app.home = None;
        app.active = (app.active + app.tabs.len() - 1) % app.tabs.len();
        app.update_destination();
    }
    let plugin_commands = app.plugins.all_commands();
    for (plugin, command) in plugin_commands {
        let Some(shortcut) = command.shortcut else {
            continue;
        };
        let mut modifiers = Modifiers::NONE;
        if shortcut.command {
            modifiers |= Modifiers::COMMAND;
        }
        if shortcut.shift {
            modifiers |= Modifiers::SHIFT;
        }
        if shortcut.alt {
            modifiers |= Modifiers::ALT;
        }
        if ctx.input_mut(|i| i.consume_key(modifiers, shortcut.key)) {
            run_plugin(app, plugin, &command.id);
            return;
        }
    }
}
