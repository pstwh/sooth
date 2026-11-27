# sooth-proj

| Pasta | O que é |
|---|---|
| [`sooth/`](sooth/README.md) | O app base: substituto do Obsidian em Rust + egui, com gravação e transcrição da aplicação legada e sincronização via GitHub |
| [`sooth-plugins/`](sooth-plugins/README.md) | Plugins em Rust: Excalidraw, Kanban e Canvas, compatíveis com os equivalentes do Obsidian |

As duas pastas formam um único workspace Cargo (este `Cargo.toml`), porque plugins precisam ser compilados junto com o app para compartilhar os tipos do egui.

```bash
make build
make run VAULT=~/caminho/do/cofre
make install
```

Em desenvolvimento o app já carrega os plugins de `target/release/`, ao lado do executável.
