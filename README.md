# sooth

A notes app I built for myself.

## Install

Linux and macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/pstwh/sooth/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/pstwh/sooth/main/install.ps1 | iex
```

The script downloads the latest release, checks its SHA-256 and installs it:

- **Linux x86_64**: in `~/.local` (glibc 2.31+: Ubuntu 20.04, Debian 11, Fedora 32 or newer). Recording needs PulseAudio or PipeWire with `pipewire-pulse`.
- **macOS** (Apple Silicon and Intel, 11+): `sooth.app` in `~/Applications` and `sooth-mcp` in `~/.local/bin`. Automatic meeting detection and screen capture are not available on macOS yet.
- **Windows x86_64**: in `%LOCALAPPDATA%\Programs\sooth`, with a Start menu shortcut. Needs a graphics driver with OpenGL 2.0 or newer and the [Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).

Set `SOOTH_VERSION` to install a specific version. The packages are also available in [Releases](https://github.com/pstwh/sooth/releases).

![sooth](docs/sooth.png)

sooth is a Markdown notes app written in Rust. It opens any Obsidian vault as it is: notes stay plain Markdown files and Obsidian's settings are respected, so both apps can share the same vault.

It grew out of my day-to-day needs and will keep evolving as they change. It does not try to be a complete Obsidian, but it has a few things that might be interesting:

- **Automatic meeting recording**: when another app uses the microphone, sooth records the audio (and the screen, if you want), transcribes it locally and creates the meeting note.
- **GitHub sync**, compatible with obsidian-git: automatic commit, pull and push using the system `git`.
- **Excalidraw, Kanban and Canvas** built in, using the same formats as the Obsidian plugins.
- **Assistant**: Claude Code or Codex inside the app, with access to the vault through an MCP server that also works outside it.
- **PDF export** with CSS styles and code highlighting.
- **Rust plugins**, installed straight from a GitHub repository.

The interface is available in English and Brazilian Portuguese and follows the system language by default.

## Meeting recorder

Calls are recorded on their own and listed by day. Each recording has a player with the screens captured during the call, markers and a transcript you can click to jump to that moment.

| Recordings | Call player |
|---|---|
| ![Recordings](docs/recordings.png) | ![Call player](docs/player.png) |

![Transcript](docs/transcript.png)

## Drawings and boards

| Excalidraw | Kanban |
|---|---|
| ![Excalidraw](docs/drawing.png) | ![Kanban](docs/kanban.png) |

## Build

Requires Rust, cmake, `clang` and, on Linux, `libpulse` and `libpipewire-0.3`.

```bash
make build
make run VAULT=~/path/to/vault
make install
```

More details in [sooth/README.md](sooth/README.md) and, for writing plugins, in [sooth-plugins/README.md](sooth-plugins/README.md).

## License

MIT
