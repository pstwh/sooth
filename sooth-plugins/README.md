# sooth-plugins

The official sooth plugins, written in Rust. Each plugin is a dynamic library (`.so` on Linux, `.dll` on Windows) that sooth loads from its plugin folders.

| Plugin | What it does |
|---|---|
| `excalidraw` | Excalidraw drawings inside sooth, compatible with Obsidian's Excalidraw plugin (`.excalidraw.md` and `.excalidraw`) |
| `kanban` | Markdown kanban boards, compatible with Obsidian's Kanban plugin (`kanban-plugin: board`), with a per-card timer |
| `canvas` | Infinite `.canvas` boards, compatible with Obsidian's Canvas (JSON Canvas) |

AI coding agents can follow [`.claude/skills/sooth-plugin/SKILL.md`](../.claude/skills/sooth-plugin/SKILL.md), a step-by-step guide to writing a plugin (Claude Code picks it up automatically in this repository; other agents can be pointed to it).

## How a plugin works

The contract lives in the `sooth-api` crate (in `../sooth/crates/sooth-api`):

- `Plugin`: the plugin itself. It declares the `Manifest` (id, name, version), the file types it opens (`file_handlers`, by suffix such as `.excalidraw.md` or by frontmatter key), palette and "New" menu commands, embeds (`![[file]]` inside notes), code blocks, side panels, pages (`pages` and `page_ui`, tabs of its own opened from the ribbon) and its settings screen.
- `FileView`: the view of a file open in a tab. It gets the egui `Ui` every frame, reports unsaved changes (`is_dirty`), saves (`save`), reloads when the file changes on disk (`file_changed`) and can handle commands (`command`): when a plugin command runs with one of its tabs active, sooth calls `FileView::command` first and only falls back to `Plugin::run_command` if the view returns `false`.
- `Host`: what sooth offers the plugin: reading and writing vault files (paths relative to the vault root), resolving `[[...]]` links, opening files, inserting text into the active note, notices, the plugin's own data and the settings of the matching Obsidian plugin (`.obsidian/plugins/<id>/data.json`).
- `sooth_api::theme`, `widgets`, `icons` and `glass`: the app's UI kit (palette, fonts, buttons, fields, Phosphor icons), so the plugin looks like sooth.

The plugin exports its constructor with a macro:

```rust
use sooth_api::{Manifest, Plugin};

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "my-plugin".into(),
            name: "My plugin".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            ..Default::default()
        }
    }
}

sooth_api::export_plugin!(MyPlugin::default());
```

Its `Cargo.toml` declares the library as `cdylib` (`rlib` is optional, handy for tests) and uses the workspace dependencies:

```toml
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
sooth-api.workspace = true
```

Always use the re-exported `egui` (`sooth_api::egui`), never a separate egui dependency.

## Build

`sooth/` and `sooth-plugins/` are separate folders but belong to a single Cargo workspace (the `Cargo.toml` at the project root). A new plugin goes into that file's `members` list.

```bash
make build   # cargo build --release --workspace (app + plugins)
make test
make lint
```

The libraries end up in `../target/release/` (`libsooth_excalidraw.so` on Linux, `sooth_excalidraw.dll` on Windows), next to the `sooth` executable. The app looks for plugins in its own folder, in `plugins/` next to it, in `~/.local/share/sooth/plugins`, in the folders set in Settings > Plugins and in the `SOOTH_PLUGINS` variable. During development, `make run` at the root already loads the freshly built plugins; `make install` copies everything to `~/.local`.

## Plugins outside this repository

A plugin can live in its own repository and be installed from Settings > Plugins > Install plugin (a GitHub repository or a local folder). The package must be a `cdylib`, depend on this repository's `sooth-api` and export the plugin with `sooth_api::export_plugin!`:

```toml
[package]
name = "sooth-my-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
sooth-api = { git = "https://github.com/pstwh/sooth", tag = "v0.5.0" }
```

To install it, sooth copies the package into a copy of its own workspace, points the dependencies on sooth crates (`sooth-api` and the others in `sooth/crates`) to the local code, removes `[workspace]`, `[profile]` and `[patch]` from the package and builds everything with `cargo build --release --workspace`. Dependencies with `workspace = true` use sooth's workspace versions. A repository can hold several plugins: every `cdylib` package that depends on `sooth-api` (up to three folders deep) is installed. If the plugin enables new features on crates used by `sooth-api` (for example `serde`), the fingerprint changes and the app rejects the plugin, so avoid changing those crates' features.

## Assistant tools (MCP)

A plugin can also give tools to `sooth-mcp`, which offers them to sooth's assistant and to any MCP client connected to it. `sooth-mcp` loads the same plugin library but only calls C functions that exchange JSON, so this part does not depend on the egui build. Add `sooth-tools` to the dependencies (`sooth-tools.workspace = true` here, or sooth's git at the same tag as `sooth-api` for an external plugin), implement `ToolProvider` and export it with `sooth_tools::export_tools!`:

```rust
use sooth_tools::serde_json::{Value, json};
use sooth_tools::{ToolContext, ToolProvider, read_only, tool};

#[derive(Default)]
struct MyTools;

impl ToolProvider for MyTools {
    fn id(&self) -> String {
        "my-plugin".into()
    }

    fn tools(&self) -> Vec<Value> {
        vec![read_only(tool("my_summary", "What this tool does", json!({}), &[]))]
    }

    fn call(&mut self, name: &str, args: &Value, context: &ToolContext) -> Result<Value, String> {
        match name {
            "my_summary" => Ok(json!({"vault": context.vault_root})),
            _ => Err(format!("unknown tool: {name}")),
        }
    }
}

sooth_tools::export_tools!(MyTools);
```

- `id` is the same as the `Manifest`'s: turning the plugin off in Settings > Plugins removes its tools too.
- `instructions` (optional) is added to the server instructions; `work_context` (optional) returns `{"days": {"YYYY-MM-DD": {...}}}` and the result shows up in each day of sooth's `work_context`, under the plugin id.
- `sooth-mcp` runs in another process, without the app: keep state in files (in the vault under `.sooth/plugins/<id>/`, or in the cache) so the app and the tools see the same thing. A tool with the same name as one of sooth's is ignored.
- Panics inside `call` become tool errors, but avoid them anyway.

## Binary compatibility

Rust plugins share egui types with the app. egui stores widget styles, drag and drop state and other data keyed by `TypeId`, and a type's `TypeId` only matches between two binaries when the crate was built with exactly the same Cargo metadata. In practice the plugin must be built in the same workspace and the same invocation (`cargo build --release --workspace`) as the app.

`sooth-api` computes an ABI fingerprint (symbol `sooth_plugin_abi`) from the `rustc` version, the versions of egui and its dependencies in `Cargo.lock`, the profile, the size of several egui types and the `TypeId`s of internal egui types. Instead of crashing, the app rejects any plugin whose fingerprint does not match and explains why in Settings > Plugins. After updating Rust or sooth, rebuild everything together.

Fonts: epaint creates font faces on demand and numbers each one with a static counter, and every plugin has its own copy of that counter. If a face were created from plugin code, its number would collide with the app's and text would render in the wrong font or with missing glyphs. That is why the app turns off system font discovery and loads every font family at the start of each frame, before calling any plugin. Plugins must not call `ctx.set_fonts` or `ctx.add_font`; use the families from `sooth_api::theme` (`theme::drawing(name, size)` gives the Excalidraw fonts: excalifont, virgil, nunito, cascadia, comic-shanns, lilita and liberation-sans).

Plugins must not panic (`panic!`, `unwrap` on user data): a panic crossing the library boundary takes the app down.

## Excalidraw

Opens and edits drawings from Obsidian's Excalidraw plugin without converting anything: `.excalidraw.md` (with `json` or `compressed-json`) and `.excalidraw`. Unknown fields are kept on save, and the settings come from `.obsidian/plugins/obsidian-excalidraw-plugin/data.json` (they can be overridden in Settings).

The editor has Excalidraw's shortcuts (V, R, D, O, A, L, P, T, E, H), straight, curved or elbow arrows that follow shapes, alignment guides while moving, pasting and dropping images, undo and copying in Excalidraw's clipboard format. `![[Drawing.excalidraw]]` embeds show a preview inside notes.
