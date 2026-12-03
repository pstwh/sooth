# sooth

![sooth](docs/sooth.png)

A notes app I built for myself.

sooth is a Markdown notes app written in Rust. It opens any Obsidian vault as it is: notes stay plain Markdown files and Obsidian's settings are respected, so both apps can share the same vault.

It grew out of my day-to-day needs and will keep evolving as they change. It does not try to be a complete Obsidian, but it has a few things that might be interesting:

- **Automatic meeting recording**: when another app uses the microphone, sooth records the audio (and the screen, if you want), transcribes it locally and creates the meeting note.
- **GitHub sync**, compatible with obsidian-git: automatic commit, pull and push using the system `git`.
- **Excalidraw, Kanban and Canvas** built in, using the same formats as the Obsidian plugins.
- **Assistant**: Claude Code or Codex inside the app, with access to the vault through an MCP server that also works outside it.
- **PDF export** with CSS styles and code highlighting.
- **Rust plugins**, installed straight from a GitHub repository.

| Excalidraw | Kanban |
|---|---|
| ![Excalidraw](docs/drawing.png) | ![Kanban](docs/kanban.png) |

The interface is in Brazilian Portuguese.

## Install

Download the package from [Releases](https://github.com/pstwh/sooth/releases):

- **Linux x86_64**: extract the `.tar.gz` and run `./install.sh`. Works on distros with glibc 2.31+ (Ubuntu 20.04, Debian 11, Fedora 32 or newer). Recording needs PulseAudio or PipeWire with `pipewire-pulse`.
- **Windows x86_64**: extract the `.zip` and open `sooth.exe`. Needs a graphics driver with OpenGL 2.0 or newer. If `VCRUNTIME140.dll` is missing, install the [Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).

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
