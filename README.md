# sooth

![sooth](docs/sooth.png)

Um Obsidian que eu fiz para mim.

O sooth é um app de notas em Rust que abre qualquer cofre do Obsidian como está: as notas continuam sendo arquivos Markdown e as configurações do Obsidian são respeitadas, então os dois convivem no mesmo cofre.

Ele nasceu das minhas demandas do dia a dia e vai evoluir conforme elas mudarem. Não tenta ser um Obsidian completo, mas tem algumas coisas que podem ser interessantes:

- **Gravação automática de reuniões**: quando outro app usa o microfone, o sooth grava o áudio (e a tela, se quiser), transcreve localmente e cria a nota da reunião.
- **Sync com o GitHub**, compatível com o obsidian-git: commit, pull e push automáticos com o `git` do sistema.
- **Excalidraw, Kanban e Canvas** nativos, nos mesmos formatos dos plugins do Obsidian.
- **Assistente**: Claude Code ou Codex dentro do app, com acesso ao cofre por um servidor MCP que também funciona fora dele.
- **Exportar PDF** com estilos CSS e realce de código.
- **Plugins em Rust**, instalados direto de um repositório do GitHub.

| Excalidraw | Kanban |
|---|---|
| ![Excalidraw](docs/drawing.png) | ![Kanban](docs/kanban.png) |

## Instalar

Baixe o pacote em [Releases](https://github.com/pstwh/sooth/releases):

- **Linux x86_64**: extraia o `.tar.gz` e rode `./install.sh`. Funciona em distros com glibc 2.31+ (Ubuntu 20.04, Debian 11, Fedora 32 ou mais novas). Para gravar, precisa do PulseAudio ou do PipeWire com `pipewire-pulse`.
- **Windows x86_64**: extraia o `.zip` e abra o `sooth.exe`. Se faltar o `VCRUNTIME140.dll`, instale o [Visual C++ Redistributable](https://aka.ms/vs/17/release/vc_redist.x64.exe).

## Compilar

Requer Rust, cmake, `clang` e, no Linux, `libpulse` e `libpipewire-0.3`.

```bash
make build
make run VAULT=~/caminho/do/cofre
make install
```

Mais detalhes em [sooth/README.md](sooth/README.md) e, para escrever plugins, em [sooth-plugins/README.md](sooth-plugins/README.md).

## Licença

MIT
