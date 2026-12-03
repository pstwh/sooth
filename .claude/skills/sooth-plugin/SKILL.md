---
name: sooth-plugin
description: Create, extend or debug a sooth plugin (Rust dynamic library loaded by the sooth notes app). Use when asked to write a sooth plugin, add a file type, editor, embed, code block renderer, side panel, page, command, settings screen or MCP tools to sooth through a plugin, or when a plugin is rejected or crashes on load.
---

# Writing a sooth plugin

sooth is a Markdown notes app written in Rust with egui. A plugin is a `cdylib` that depends on the `sooth-api`
crate and exports a constructor with `sooth_api::export_plugin!`. The app loads it at startup and calls it every
frame on the UI thread. The contract is `sooth/crates/sooth-api/src/lib.rs`: read it before writing code, it is
short and the source of truth. The official plugins in `sooth-plugins/` (`canvas` is the smallest, `kanban` and
`excalidraw` are complete editors) are the reference implementations.

## 1. Decide where the plugin lives

- **Inside this repository**: create `sooth-plugins/<name>/`, add it to `members` in the root `Cargo.toml`, use
  workspace dependencies (`sooth-api.workspace = true`). Build with the app (`make build`).
- **In its own repository**: depend on sooth by git at a release tag. Users install it from
  Settings > Plugins > Install plugin (GitHub URL or local folder). sooth then copies the package into its own
  workspace, rewrites every dependency on a sooth crate (`sooth-api`, `sooth-tools`, `sooth-i18n`...) in
  `[dependencies]`, `[dev-dependencies]` and `[build-dependencies]` to the local path, drops `[workspace]`,
  `[profile]` and `[patch]` from the package and builds everything together. A repository may contain several
  plugins (every `cdylib` that depends on `sooth-api`, up to three folders deep).

## 2. Cargo.toml

```toml
[package]
name = "sooth-hello"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
sooth-api = { git = "https://github.com/pstwh/sooth", tag = "v0.6.0" }
sooth-i18n = { git = "https://github.com/pstwh/sooth", tag = "v0.6.0" }

[build-dependencies]
sooth-i18n = { git = "https://github.com/pstwh/sooth", tag = "v0.6.0" }
```

Inside this repository use `sooth-api.workspace = true` and `sooth-i18n.workspace = true` instead. `rlib` is only
needed for unit tests. Drop `sooth-i18n` if the plugin has no user-visible text.

## 3. The plugin

```rust
mod i18n;

use std::path::{Path, PathBuf};

use sooth_api::egui::Ui;
use sooth_api::{Command, CommandContext, FileHandler, FileView, Host, Manifest, Plugin, icons, widgets};

use crate::i18n::{t, tf};

#[derive(Default)]
pub struct HelloPlugin;

sooth_api::export_plugin!(HelloPlugin::default());

impl Plugin for HelloPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "hello".into(),
            name: t("hello.name").into(),
            version: env!("CARGO_PKG_VERSION").into(),
            description: t("hello.description").into(),
            author: "Your Name".into(),
        }
    }

    fn file_handlers(&self) -> Vec<FileHandler> {
        vec![FileHandler {
            id: "hello".into(),
            label: t("hello.file_label").into(),
            icon: icons::NOTE.into(),
            suffixes: vec![".hello".into()],
            frontmatter_keys: Vec::new(),
        }]
    }

    fn open_file(&mut self, _handler: &str, path: &Path, host: &mut dyn Host) -> Option<Box<dyn FileView>> {
        let text = host.read_string(path).unwrap_or_default();
        Some(Box::new(HelloView { path: path.to_path_buf(), text, dirty: false }))
    }

    fn commands(&self) -> Vec<Command> {
        vec![Command {
            id: "new".into(),
            name: t("hello.new").into(),
            icon: icons::PLUS.into(),
            in_new_menu: true,
            ..Default::default()
        }]
    }

    fn run_command(&mut self, id: &str, context: &CommandContext, host: &mut dyn Host) {
        if id != "new" {
            return;
        }
        let folder = context.folder.clone().unwrap_or_else(|| host.new_note_folder(None));
        let path = host.unique_path(&folder, t("hello.untitled"), "hello");
        match host.write(&path, b"") {
            Ok(()) => host.open(&path, false),
            Err(err) => host.error(&tf("hello.create_failed", &[("error", &err)])),
        }
    }
}

struct HelloView {
    path: PathBuf,
    text: String,
    dirty: bool,
}

impl FileView for HelloView {
    fn ui(&mut self, ui: &mut Ui, _host: &mut dyn Host) {
        widgets::section_title(ui, t("hello.title"));
        if ui.text_edit_multiline(&mut self.text).changed() {
            self.dirty = true;
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn set_path(&mut self, path: PathBuf) {
        self.path = path;
    }

    fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn save(&mut self, host: &mut dyn Host) -> Result<(), String> {
        host.write(&self.path, self.text.as_bytes()).map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }

    fn file_changed(&mut self, host: &mut dyn Host) {
        if !self.dirty {
            self.text = host.read_string(&self.path).unwrap_or_default();
        }
    }
}
```

What else `Plugin` can provide (all optional, see `sooth-api`):

| Method | Use |
|---|---|
| `load` / `unload` | called when a vault opens or closes; read settings here |
| `file_handlers` + `open_file` | open files by suffix (`.excalidraw.md`) or frontmatter key (`kanban-plugin`) in a tab |
| `commands` + `run_command` | palette, "New" menu (`in_new_menu`), ribbon (`in_ribbon`), keyboard `shortcut`; with a plugin tab active `FileView::command` is tried first |
| `embed` | draw `![[file]]` embeds inside notes; return `true` when handled |
| `code_block_languages` + `code_block` | render fenced code blocks of those languages in reading mode |
| `preview` | thumbnail of a file (for example in search or hover) |
| `panels` + `panel_ui` | side panel in the right sidebar |
| `pages` + `page_ui` | a tab of its own opened from the ribbon |
| `has_settings` + `settings_ui` | section in Settings > Plugins |
| `tick` | called every frame, also when no view is visible; keep it cheap |
| `file_event` | vault file created, modified, deleted or renamed |
| `merge` | three-way merge of the plugin's files during git sync conflicts |

`Host` gives everything the plugin may touch: vault reads and writes with paths relative to the vault root,
`resolve_link`/`link_text` for `[[links]]`, `unique_path`, `attachment_path`, `open`, `open_link`, `open_url`,
`insert_at_cursor`, `notify`/`error`, `plugin_data`/`save_plugin_data` (JSON stored by sooth),
`obsidian_plugin_data` (reads `.obsidian/plugins/<id>/data.json`), `cache_dir`, `render_markdown`,
`ask_assistant` and `is_dark`. Always go through `Host` for vault files so sooth sees the change.

UI kit: use `sooth_api::theme` (`Palette::of(ctx)`, fonts `regular/medium/semibold/mono(size)`, `tint`),
`sooth_api::widgets` (`icon_button`, `toggle`, `segmented`, `text_field`, `search_field`, `form_row`,
`section_title`, `group`, `separator`, `menu_item`, `empty_state`, `chip`...), `sooth_api::icons` (Phosphor glyph
constants) and `sooth_api::glass` so the plugin looks like the rest of the app.

## 4. Translations

The interface is multi-language (English and Portuguese, following the system by default). Every user-visible
string goes through the plugin's own catalog:

- `build.rs`: `fn main() { sooth_i18n::build::bundle(); }`
- `src/i18n.rs`:

  ```rust
  sooth_i18n::catalog!();

  #[cfg(test)]
  mod tests {
      #[test]
      fn translations_are_complete() {
          let problems = sooth_i18n::check::problems(super::catalog(), concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
          assert!(problems.is_empty(), "{problems:#?}");
      }
  }
  ```

- `locales/en/hello.toml` and `locales/pt/hello.toml` with the same keys:

  ```toml
  [hello]
  name = "Hello"
  create_failed = "Could not create the file: {error}"
  cards.one = "{count} card"
  cards.other = "{count} cards"
  ```

  Only `[section]` headers and single-line `key = "value"` strings (escapes `\"`, `\\`, `\n`, `\t`, `\uXXXX`).
- In code: `t("hello.name")` returns `&'static str`, `tf("key", &[("error", &err)])` fills `{placeholders}`,
  `tn("hello.cards", count, &[])` picks `.one`/`.other`. Keys must be string literals (the test scans for them).
- sooth calls `Plugin::set_language` before `load` and whenever the user switches language, then re-reads
  `manifest`, `commands`, `file_handlers`, `panels` and `pages`. Do not override `set_language`, and do not cache
  translated strings in plugin state.
- Never translate what is written to the user's files (file formats, frontmatter, headings the format depends on).

## 5. Tools for the assistant (optional)

A plugin can also expose MCP tools to `sooth-mcp` (used by sooth's assistant and any MCP client). Add
`sooth-tools` (same source as `sooth-api`), implement `sooth_tools::ToolProvider` (`id` equal to the manifest id,
`tools`, `call`, optional `instructions` and `work_context`) and export it with `sooth_tools::export_tools!`.
`sooth-mcp` runs in another process without the app and without egui: keep shared state in files (for example
`.sooth/plugins/<id>/` in the vault). Tool names, descriptions and outputs are for AI agents: write them in English.
See "Assistant tools (MCP)" in `sooth-plugins/README.md` for a full example.

## 6. Rules that prevent crashes

- **Build with the app.** egui keys internal state by `TypeId`, which only matches when the plugin and the app are
  built in the same Cargo workspace and invocation. sooth checks an ABI fingerprint (`sooth_plugin_abi`) and
  rejects mismatched plugins in Settings > Plugins ("compiled for another version"). After updating Rust or sooth,
  rebuild everything together.
- **Use `sooth_api::egui`**, never a separate `egui` dependency.
- **Do not change features of crates `sooth-api` uses** (egui, serde, getrandom...). Feature unification changes the
  fingerprint. If a dependency pulls new features into such a crate, the plugin will be rejected: inspect with
  `cargo tree -e features -i <crate>`.
- **Never panic.** A panic crossing the library boundary takes down the app. No `unwrap`/`expect` on file contents,
  user input or I/O; return errors and report them with `host.error`.
- **Never touch fonts** (`ctx.set_fonts`, `ctx.add_font`): each library has its own font counters. Use the families
  from `sooth_api::theme` (`theme::drawing(name, size)` has the Excalidraw fonts).
- **Keep files compatible.** When editing a format shared with Obsidian or other tools, preserve unknown fields and
  formatting on save; implement `merge` if git sync conflicts on these files are likely.
- **Stay fast.** `ui`, `tick`, `embed` and `code_block` run every frame: cache parsed files (keyed by
  `host.modified(path)`) and do heavy work on a thread.

## 7. Build, run and test

Inside this repository:

```bash
make build                      # app + all plugins, release
make run VAULT=~/path/to/vault  # starts sooth with the freshly built plugins
cargo test -p sooth-hello
cargo clippy -p sooth-hello --all-targets -- -D warnings
```

The app loads plugins from its own folder, `plugins/` next to the executable, `~/.local/share/sooth/plugins`, the
folders set in Settings > Plugins and the `SOOTH_PLUGINS` variable. Load errors are listed in Settings > Plugins.
Test against a copy of a vault, never the user's real one.

For an external repository, check it compiles with `cargo build --release`, then install it in sooth from the
local folder (Settings > Plugins > Install plugin) to build it the way users will.

## Checklist

- [ ] `cdylib`, depends on `sooth-api`, exports with `sooth_api::export_plugin!`
- [ ] unique `Manifest.id`, version from `CARGO_PKG_VERSION`
- [ ] all user-visible text in `locales/en` and `locales/pt`, completeness test passes
- [ ] vault access only through `Host`, paths relative to the vault
- [ ] no panics on bad input, errors reported with `host.error`
- [ ] no new features on shared crates, no separate egui, no font changes
- [ ] dirty state, `save` and `file_changed` handled for every `FileView`
- [ ] tests and clippy pass
