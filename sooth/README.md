# sooth

The app: editor, recordings, sync, assistant and the MCP server. Plugins live in [`../sooth-plugins`](../sooth-plugins/README.md).

## Obsidian compatible

A vault is just a folder of `.md` files. sooth reads and writes Obsidian's settings (`.obsidian/app.json`, daily notes, templates, bookmarks, obsidian-git, Excalidraw), uses the `.trash/` folder and ignores files starting with `.`. Inside the vault it only creates `.sooth/`.

It has what you would expect: wikilinks and embeds, callouts, tasks, tables, properties, backlinks, graph, tags, search with Obsidian's syntax, quick switcher (Ctrl+O), command palette (Ctrl+P), tabs, daily notes, templates, version history from git and light or dark theme. Changes made outside the app show up right away.

## Recordings

- **Automatic**: when another app uses the microphone, sooth records and, when it ends, creates a note in `Reuniões/YYYY/MM/DD/`.
- **Manual**: Ctrl+Shift+R records into the open note; Ctrl+Shift+K marks the moment.
- **Screen**: optionally saves the screen whenever it changes (X11, Wayland and Windows).
- **Local transcription** with llama.cpp + Qwen3-ASR (`sooth-asr-server`), in a collapsed callout in the note.
- Audio stays outside the vault, in `~/.local/share/sooth/recordings/`; the note only keeps the link and the transcript.

## Sync

Works like obsidian-git and reads its settings: automatic interval, pull on open, commit messages, merge or rebase. Ctrl+Shift+S commits, pulls and pushes. The Git panel shows changes and conflicts, and the start screen can clone a vault from GitHub.

## Assistant and MCP

- **Assistant**: Claude Code, Codex or any other terminal program running inside the app, in the vault folder, already set up with your connections and a prompt about the vault.
- **Suggestions**: edits made by the assistant become suggestions with a preview (a diff in notes, colors in drawings) to approve or discard.
- **Your day**: a daily summary with tasks, meetings and recent notes.
- **Connections**: extra MCP servers (Notion, Linear, GitHub...), which can also be routed through `sooth-mcp`.

`sooth-mcp` exposes the vault to any MCP client: it searches, reads, links and edits notes, tasks, recordings, transcripts and drawings.

```bash
claude mcp add sooth -- ~/.local/bin/sooth-mcp
claude mcp add sooth -- ~/.local/bin/sooth-mcp --vault ~/Documents/MyVault
sooth-mcp --http   # 127.0.0.1:8976/mcp
```

## PDF export

From the note's "⋯" menu. Uses an installed Chromium-based browser, with CSS styles (Obsidian snippets work), code highlighting, Mermaid, KaTeX and an option to format code.

## Plugins

Excalidraw, Kanban (with a per-card timer) and Canvas are included. More can be installed from a GitHub repository or a local folder in Settings > Plugins: sooth builds the plugin together with its own code, because both need the same egui build.

## Shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+O / Ctrl+P | Quick switcher / command palette |
| Ctrl+N / Ctrl+Shift+D | New note / today's note |
| Ctrl+Shift+F / Ctrl+F | Global search / find in note |
| Ctrl+E | Toggle editing and reading |
| Ctrl+Shift+A / Ctrl+G | Assistant / graph |
| Ctrl+Shift+R / Ctrl+Shift+K | Record / marker |
| Ctrl+Shift+S | Sync |
| Ctrl+, | Settings |

## Build

```bash
make build      # app, sooth-mcp, sooth-asr-server and plugins
make test
make install    # ~/.local
make release    # Linux package built in Docker (glibc 2.31+)
```

Always build the whole workspace (`make build` or `cargo build --release --workspace`): building only `-p sooth` makes the app reject the plugins.

## Layout

```
sooth/crates/
  sooth-app/         egui app
  sooth-api/         plugin contract and shared UI kit
  sooth-vault/       vault index, links, search and Obsidian settings
  sooth-sync/        git sync
  sooth-audio/       audio capture and player
  sooth-screen/      screen capture
  sooth-recordings/  recordings and transcripts
  sooth-transcribe/  transcription client and server
  sooth-mcp/         vault MCP server
```

## Limitations

- Math is shown as text in the app (it is rendered in PDFs).
- Audio that is not OGG Opus plays in the system player and is not transcribed.
