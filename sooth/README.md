# sooth

O app: editor, gravações, sincronização, assistente e o servidor MCP. Os plugins ficam em [`../sooth-plugins`](../sooth-plugins/README.md).

## Compatível com o Obsidian

O cofre é só uma pasta de `.md`. O sooth lê e grava as configurações do Obsidian (`.obsidian/app.json`, notas diárias, modelos, favoritos, obsidian-git, Excalidraw), usa a lixeira `.trash/` e ignora arquivos que começam com `.`. Dentro do cofre ele só cria `.sooth/`.

Tem o que se espera: wikilinks e embeds, callouts, tarefas, tabelas, propriedades, menções, grafo, tags, busca com a sintaxe do Obsidian, troca rápida (Ctrl+O), paleta (Ctrl+P), abas, nota diária, modelos, histórico de versões pelo git e tema claro ou escuro. Mudanças feitas fora do app aparecem na hora.

## Gravações

- **Automática**: quando outro app usa o microfone, o sooth grava e, ao terminar, cria uma nota em `Reuniões/AAAA/MM/DD/`.
- **Manual**: Ctrl+Shift+R grava na nota aberta; Ctrl+Shift+K marca o momento.
- **Tela**: opcionalmente salva a tela quando ela muda (X11, Wayland e Windows).
- **Transcrição local** com llama.cpp + Qwen3-ASR (`sooth-asr-server`), num callout recolhido na nota.
- O áudio fica fora do cofre, em `~/.local/share/sooth/recordings/`; a nota guarda só o link e a transcrição.

## Sincronização

Funciona como o obsidian-git e lê as configurações dele: intervalo automático, pull ao abrir, mensagens de commit, merge ou rebase. Ctrl+Shift+S faz commit, pull e push. O painel Git mostra as alterações e os conflitos, e a tela inicial clona um cofre do GitHub.

## Assistente e MCP

- **Assistente**: Claude Code, Codex ou outro programa de terminal rodando dentro do app, na pasta do cofre, já com as conexões e um prompt sobre o cofre.
- **Sugestões**: edições do assistente viram sugestões com prévia (diff na nota, cores no desenho) para aprovar ou descartar.
- **Seu dia**: resumo diário com tarefas, reuniões e notas recentes.
- **Conexões**: servidores MCP extras (Notion, Linear, GitHub...), que também podem passar pelo `sooth-mcp`.

O `sooth-mcp` expõe o cofre para qualquer cliente MCP: busca, lê, relaciona e edita notas, tarefas, gravações, transcrições e desenhos.

```bash
claude mcp add sooth -- ~/.local/bin/sooth-mcp
claude mcp add sooth -- ~/.local/bin/sooth-mcp --vault ~/Documentos/MeuCofre
sooth-mcp --http   # 127.0.0.1:8976/mcp
```

## Exportar PDF

No menu "⋯" da nota. Usa um navegador Chromium instalado, com estilos CSS (snippets do Obsidian funcionam), realce de código, Mermaid, KaTeX e opção de formatar o código.

## Plugins

Excalidraw, Kanban (com cronômetro por card) e Canvas vêm junto. Em Ajustes > Plugins dá para instalar outros a partir de um repositório do GitHub ou de uma pasta: o sooth compila o plugin junto com o próprio código, porque os dois precisam da mesma compilação do egui.

## Atalhos

| Atalho | Ação |
|---|---|
| Ctrl+O / Ctrl+P | Troca rápida / paleta de comandos |
| Ctrl+N / Ctrl+Shift+D | Nova nota / nota de hoje |
| Ctrl+Shift+F / Ctrl+F | Busca global / buscar na nota |
| Ctrl+E | Alternar edição e leitura |
| Ctrl+Shift+A / Ctrl+G | Assistente / grafo |
| Ctrl+Shift+R / Ctrl+Shift+K | Gravar / marcador |
| Ctrl+Shift+S | Sincronizar |
| Ctrl+, | Ajustes |

## Build

```bash
make build      # app, sooth-mcp, sooth-asr-server e plugins
make test
make install    # ~/.local
make release    # pacote para Linux compilado no Docker (glibc 2.31+)
```

Compile sempre o workspace inteiro (`make build` ou `cargo build --release --workspace`): compilar só `-p sooth` faz o app recusar os plugins.

## Estrutura

```
sooth/crates/
  sooth-app/         app egui
  sooth-api/         contrato dos plugins e kit visual
  sooth-vault/       índice do cofre, links, busca e configurações do Obsidian
  sooth-sync/        sincronização git
  sooth-audio/       captura de áudio e player
  sooth-screen/      captura de tela
  sooth-recordings/  gravações e transcrições
  sooth-transcribe/  cliente e servidor de transcrição
  sooth-mcp/         servidor MCP do cofre
```

## Limitações

- Matemática aparece como texto no app (no PDF é renderizada).
- Áudios que não são OGG Opus tocam no player do sistema e não são transcritos.
