# sooth

Substituto do Obsidian em Rust com egui, com o visual da aplicação legada e as coisas de áudio dela: gravação manual e automática de reuniões e transcrição local. Abre qualquer cofre do Obsidian como está, sem importar nem converter nada, e é extensível por plugins em Rust.

## Compatibilidade com o Obsidian

O cofre é só uma pasta de arquivos `.md`. O sooth lê e grava as mesmas configurações do Obsidian, então os dois podem conviver no mesmo cofre:

| O que | Onde | Comportamento |
|---|---|---|
| Arquivos e links | `.obsidian/app.json` | pasta de anexos (`/`, `./`, `./Assets`, pasta fixa), local de novas notas, formato dos links (mais curto, relativo, absoluto), `[[wikilinks]]` ou links markdown, atualizar links ao renomear |
| Notas diárias | `.obsidian/daily-notes.json` | pasta, formato (moment.js: `YYYY-MM-DD`, `dddd`, `[literal]`...) e modelo. Sem configuração, o sooth usa `Diário/AAAA/MM/DD/AAAA-MM-DD.md` e grava isso no arquivo para o Obsidian seguir igual |
| Modelos | `.obsidian/templates.json` | pasta, `{{title}}`, `{{date}}`, `{{time}}`, `{{date:FORMATO}}` |
| Favoritos | `.obsidian/bookmarks.json` | arquivos, pastas, buscas, títulos e grupos; itens desconhecidos são preservados |
| Excalidraw | `.obsidian/plugins/obsidian-excalidraw-plugin/data.json` | plugin `excalidraw` |
| Git | `.obsidian/plugins/obsidian-git/data.json` | sincronização (abaixo) |
| Lixeira | `.trash/` | apagar move para a lixeira do cofre |

Arquivos e pastas que começam com `.` são ignorados no índice, como no Obsidian.

## Recursos

- Explorador de arquivos com pastas, ordenação (nome, modificação, criação), arrastar e soltar para mover (os links são atualizados), menus de contexto, renomear, mover para, apagar, nova nota/pasta e os comandos "Novo" dos plugins.
- Editor markdown com realce no estilo do live preview: títulos maiores, marcações esmaecidas, links, tags, código, destaques `==...==`, tarefas, citações, callouts, frontmatter e comentários `%%...%%`. Título editável no topo da nota (renomeia o arquivo).
  - Autocompletar de `[[` (notas, anexos, aliases e `#título` de outra nota) e de `#tags`.
  - Ctrl+B, Ctrl+I, Ctrl+K, Ctrl+Enter (alterna tarefa), continuação automática de listas, Ctrl+clique segue links, colar imagem (salva na pasta de anexos como `Pasted image AAAAMMDDHHmmss.png`), soltar arquivos na nota, buscar e substituir (Ctrl+F).
  - Modos Editar, Ler e Dividir (Ctrl+E alterna). Salvamento automático.
- Leitura fiel ao Obsidian: propriedades do frontmatter, wikilinks e links markdown (resolvidos como no Obsidian, com `#título` e `#^bloco`), links para notas inexistentes (clicar cria), embeds `![[nota]]`, `![[nota#seção]]`, `![[imagem.png|300]]`, `![[audio.ogg]]` com player, callouts (todos os tipos, recolhíveis com `-`/`+`), tarefas clicáveis, tabelas com alinhamento, notas de rodapé, matemática (como texto), código com cópia, destaques, tags clicáveis, ids de bloco ocultos.
- Abas com histórico (voltar e avançar), reabrir aba fechada, arrastar para reordenar, Ctrl+1..9.
- Troca rápida (Ctrl+O) com busca aproximada em notas, anexos e aliases; Shift+Enter cria a nota. Paleta de comandos (Ctrl+P) com todos os comandos e os dos plugins.
- Busca global (Ctrl+Shift+F) com frases entre aspas, `-excluir`, `tag:#x`, `path:pasta`, `file:nome`, trechos destacados e clique que leva à linha.
- Menções (backlinks), menções sem link, links de saída, links ainda não criados, estrutura de títulos com o título atual destacado, grafo local e informações da nota no painel direito.
- Grafo global e local com simulação de forças, filtro por caminho, tags, anexos, links não criados e órfãs, arrastar nós, zoom e enquadramento.
- Tags (com hierarquia `pai/filho`), favoritos, nota diária (Ctrl+Shift+D, anterior e próxima; notas do dia antigas soltas continuam sendo encontradas pelo nome, e "Organizar notas do dia e reuniões em pastas por data" move as soltas para as pastas por data, atualizando os links), inserir modelo (Alt+T), inserir data e hora, nota aleatória, histórico de versões de uma nota pelo git (ver e restaurar).
- Mudanças feitas fora do sooth (Obsidian aberto, sync, editor externo) aparecem na hora: o índice é atualizado e as notas abertas são recarregadas.
- Tema claro, escuro ou do sistema, tamanho da fonte (Ctrl+= e Ctrl+-), largura de leitura, bandeja do sistema.

## Exportar PDF

No menu "⋯" da nota, no menu de contexto do explorador ou na paleta ("Exportar a nota como PDF"). A janela permite escolher o estilo, o tamanho da página (A4, Carta, A3, A5), a orientação, incluir o título e abrir o PDF depois; "Ver no navegador" mostra a prévia antes de salvar.

O markdown vira HTML com as mesmas classes do modo de leitura do Obsidian (`.markdown-preview-view`, `.markdown-rendered`, callouts, embeds, tags, tarefas), e o PDF é gerado por um navegador baseado no Chromium (Chrome, Chromium, Brave, Edge ou Vivaldi; `SOOTH_PDF_BROWSER` força um caminho), que respeita `@page` (margens, tamanho e numeração com `@bottom-right`). Diagramas Mermaid e fórmulas usam mermaid.js e KaTeX via CDN.

Estilos são arquivos CSS, e qualquer snippet CSS do Obsidian funciona sem mudanças:

- `~/.config/sooth/styles/*.css`: estilos seus, disponíveis em todos os cofres ("+" na janela cria um a partir de um modelo);
- `.sooth/styles/*.css` dentro do cofre: estilos do cofre, que vão junto no sync;
- `.obsidian/snippets/*.css`: os snippets do Obsidian do cofre.

O estilo "Padrão" é embutido. O último estilo e as opções de página ficam salvos.

## Gravações

O mesmo motor da aplicação legada (PulseAudio no Linux, WASAPI no Windows, OGG Opus, captura de tela X11/Wayland/Windows):

- **Áudio e telas ficam fora do cofre**, em `~/.local/share/sooth/recordings/<id>/` (`session.json`, `audio.ogg`, `frames/*.webp`, `transcript.md`), só no computador que gravou. No cofre fica só a nota, com um link `[Gravação 27/11/2026 10:00 · 42 min](sooth://recording/<id>)` que o sooth mostra como cartão com player, e a transcrição. No Obsidian o link aparece como link comum; num computador sem o áudio o cartão avisa e a transcrição continua na nota.
- **Gravar** (botão vermelho na faixa de ícones ou Ctrl+Shift+R) grava microfone e áudio do sistema e insere o link na nota aberta; marcadores (Ctrl+Shift+K) viram linhas `- [mm:ss]` logo abaixo.
- **Gravação automática**: quando outro app usa o microfone (uma reunião), o sooth grava e, ao terminar, cria uma nota em `Reuniões/AAAA/MM/DD/`. Gravações curtas demais são descartadas.
- **Captura de tela**: durante a gravação o sooth salva a tela quando ela muda (detecção de mudança, WebP). Em Ajustes > Áudio há chaves separadas para as reuniões (automáticas) e para as gravações manuais. No Wayland o sistema pergunta na primeira vez quais telas compartilhar e o sooth guarda a permissão.
- **Transcrição** pelo `sooth-asr-server` ou localmente com llama.cpp + Qwen3-ASR. O texto vai para `transcript.md` da gravação e para a nota, num callout recolhido `> [!transcript]-` logo abaixo do link, com marcações `[mm:ss]`.
- **Gravações** (ícone de onda): lista por dia com player, duração, telas, status de transcrição e "Transcrever pendentes". Clicar abre a gravação: player, a tela de cada momento sincronizada com o áudio (miniaturas clicáveis), marcadores e a transcrição clicável por tempo. Apagar move a gravação para `recordings/.trash`.
- **Áudios antigos dentro do cofre**: a tela de Gravações oferece "Mover todos para fora do cofre", que leva o áudio para a pasta de gravações, troca o `![[...ogg]]` da nota pelo link e guarda a transcrição que já existia.
- Se um card do kanban estiver com o cronômetro ligado, a gravação fica associada a ele.

## Kanban com tempo

O plugin Kanban (formato do Obsidian Kanban) tem cronômetro por card: ▶ no card (ou no menu de contexto) inicia, ■ para. Só um card fica ativo por vez; ele aparece no cabeçalho do quadro e no painel esquerdo, e continua contando com o app fechado. Cada card ganha um id de bloco do Obsidian no fim da linha (`^s1a2b3c`, escondido na visualização) para o tempo continuar ligado a ele mesmo se o texto mudar.

O tempo fica em `.sooth/time/<computador>/AAAA-MM.jsonl` dentro do cofre (um arquivo por computador, então o sync não gera conflito). "Detalhes e tempo" no menu do card mostra o total, os períodos e as gravações ligadas ao card. A primeira tag do card vira o projeto do período.

## Importar da aplicação legada

Ajustes > Áudio > "Importar da aplicação legada" (ou a paleta) lê o banco da aplicação legada a partir de uma cópia, sem nunca alterar o original:

- cada gravação vira uma nota de reunião com marcadores, card e projeto no frontmatter e a transcrição (os canais "Você" e "Outros" intercalados por tempo);
- áudio e telas continuam nos arquivos da aplicação legada (ou são copiados para a pasta de gravações, se preferir);
- os cards viram o quadro `Aplicação legada.md` (colunas, tags, descrição e arquivados) e o histórico de tempo de cada card entra no registro de tempo;
- rodar de novo só traz o que ainda não foi importado.

## Sincronização com o GitHub

Funciona como o plugin obsidian-git, usando o `git` do sistema (as chaves SSH e o credential helper que você já usa):

- Lê as configurações do obsidian-git do cofre: intervalo de sincronização automática (`autoSaveInterval`), pull automático, pull ao abrir, mensagens de commit com `{{date}}`, `{{hostname}}`, `{{numFiles}}` e `{{files}}`, formato da data, merge, rebase ou reset, pull antes do push, desativar push, listar arquivos no corpo e `basePath` (repositório numa subpasta do cofre).
- Sincronizar (Ctrl+Shift+S) faz commit de tudo, pull e push, como o "Commit-and-sync" do obsidian-git. Também há commit, pull e push separados.
- Painel Git: branch, à frente/atrás, remoto, alterações com tipo, mensagem de commit, descartar alteração, conflitos com instruções.
- Criar repositório e ligar a um remoto, clonar um cofre do GitHub na tela inicial, token para HTTPS (guardado só neste computador).
- Alterações em Ajustes > Sincronização ficam em `.sooth/sync.json`; "Gravar também no obsidian-git" copia para o `data.json` do plugin.

## Plugins

Plugins são bibliotecas Rust carregadas em tempo de execução (veja `../sooth-plugins/README.md`). Eles podem abrir tipos de arquivo (por sufixo ou por chave do frontmatter), registrar comandos na paleta, no menu "Novo" e na faixa de ícones, desenhar embeds `![[...]]` e blocos de código nas notas, adicionar painéis ao painel direito e ter tela de ajustes. O app recusa plugins compilados com uma ABI diferente em vez de travar. Ajustes > Plugins lista os plugins, liga e desliga cada um e mostra os que não carregaram e por quê.

Plugins também podem ter páginas próprias, abertas como abas a partir da faixa de ícones ou da paleta.

Plugins incluídos: Excalidraw, Kanban (com cronômetro) e Canvas.

**Instalar plugin** (Ajustes > Plugins): informe um repositório do GitHub (`usuario/repo` ou a URL) ou uma pasta local com o código. Como o plugin precisa da mesma compilação do egui que o app, o sooth compila o plugin junto com o próprio código, na mesma versão do Rust:

- o código do sooth vem do pacote do release (`share/sooth/source.tar.gz`) ou, num app compilado do repositório, da própria pasta do repositório;
- se o `rustc` do sistema for outro, o sooth usa (e instala, se faltar) a mesma versão pelo `rustup`;
- a primeira instalação compila o sooth inteiro (alguns minutos e as mesmas dependências de sistema do build); as seguintes reaproveitam `~/.cache/sooth/plugin-build`;
- o plugin vai para `~/.local/share/sooth/plugins/installed/`, com "Atualizar" (baixa e compila de novo), "Remover" e "Recompilar todos" quando o sooth muda de versão.

Veja `../sooth-plugins/README.md` para escrever um plugin fora deste repositório.

O botão ↻ no cabeçalho de Arquivos (ou "Atualizar os arquivos do cofre" na paleta) relê o cofre do disco sem fechar as abas, útil depois de mudanças feitas por fora (sync, outro editor).

## Assistente e Conexões

As duas primeiras abas são fixas:

- **Assistente**: escolha Claude Code, Codex ou outro programa de terminal. Ele roda no próprio sooth, desenhado com o visual do app (sem cara de terminal), dentro da pasta do cofre. Na abertura o sooth já injeta todas as conexões ligadas e um prompt explicando o cofre: no Claude Code via `--mcp-config` e `--append-system-prompt`, no Codex via `-c mcp_servers.*` e `developer_instructions`, e em outros comandos pelas variáveis `SOOTH_MCP_CONFIG`, `SOOTH_VAULT` e `SOOTH_SYSTEM_PROMPT`. Nada é gravado na configuração do Claude Code ou do Codex. "Citar nota aberta" coloca `@caminho` da nota na conversa; arrastar arquivos cita os caminhos.
- **Seu dia**: aba fixa que abre sozinha na primeira abertura do dia, quando o assistente escolhido é o Claude Code ou o Codex. Mostra um resumo do que está previsto escrito pelo assistente, sugestões para os próximos dias (cada uma com "Fazer com o assistente") (nota do dia e de ontem, tarefas, reuniões e notas recentes e as outras conexões), as tarefas atrasadas, de hoje e dos próximos 7 dias (marcáveis ali mesmo, com prazo `📅 AAAA-MM-DD` ou `@{AAAA-MM-DD}`), as notas mexidas por último e os resumos dos dias anteriores. "Conversar sobre isso" leva o resumo para o Assistente. O resumo roda com `claude -p --no-session-persistence` (só as ferramentas de leitura do sooth e as conexões ligadas em Conexões ficam liberadas) ou `codex exec --ephemeral --sandbox read-only` e fica guardado por dia. Dá para desligar em Ajustes > Assistente.
- **Assistente no painel direito**: a primeira aba do painel direito é um chat curto com o mesmo assistente (Claude Code via `claude -p --output-format stream-json --resume`, ou Codex via `codex exec --json`). Ele sabe qual arquivo está aberto ("Vendo: …") e pode ler o cofre, mas não grava nada diretamente: as edições passam pelas ferramentas do sooth e viram sugestões.
- **Sugestões com prévia**: quando um assistente do sooth edita uma nota ou um desenho, a mudança vira uma sugestão (o `sooth-mcp` roda com `SOOTH_MCP_PROPOSE=1` e guarda as sugestões em `~/.local/share/sooth/proposals/`). Numa nota aparece um cartão com as diferenças linha a linha; num desenho Excalidraw a prévia fica no próprio canvas (novos em verde, alterados em laranja, removidos em vermelho). Aprovar grava; reprovar descarta. Edições seguintes no mesmo arquivo continuam a partir da sugestão pendente.
- **Falar sobre isso no assistente**: no menu de contexto de arquivos e pastas, abre o Assistente com `@caminho` já escrito.
- **Conexões**: servidores MCP extras (programa local, HTTP ou SSE) com teste de conexão que mostra quantas ferramentas cada um oferece. Tem atalhos para Notion, Linear, GitHub, Context7, arquivos do computador e leitura de páginas, e importa as conexões que você já usa no Claude Code, Claude Desktop ou Cursor. O servidor do próprio sooth (notas, gravações, transcrições, tarefas) está sempre ligado. As conexões ficam em `~/.config/sooth/config.json` (permissão 0600).
- **Também pelo MCP do sooth**: cada conexão local ou HTTP pode passar pelo próprio `sooth-mcp`, que vira um gateway. Um Claude Code, Codex ou Claude Desktop de fora conecta só o `sooth` e recebe também as ferramentas dessa conexão, com o nome `<conexão>__<ferramenta>` (por exemplo `github__search_issues`). O `sooth-mcp` inicia ou conecta os servidores marcados ao abrir, repassa as chamadas sem mexer na resposta e inclui nas instruções o que cada um diz de si. Conexões SSE e as que pedem login no navegador (OAuth) não passam pelo gateway: ligue-as direto no assistente.

## MCP: o sooth como segundo cérebro

O `sooth-mcp` expõe o cofre para o Claude (ou qualquer cliente MCP): ele busca, lê, relaciona e escreve notas no mesmo cofre que o app usa. O que ele grava aparece na hora no sooth (e no Obsidian), porque são arquivos Markdown comuns.

Em Ajustes > Assistente o app mostra o comando pronto para registrar no Claude Code (com o cofre aberto) e pode servir o MCP via HTTP enquanto estiver aberto.

```bash
make install
claude mcp add sooth -- ~/.local/bin/sooth-mcp
claude mcp add sooth -- ~/.local/bin/sooth-mcp --vault ~/Documentos/MeuCofre   # cofre fixo
```

Sem `--vault`, usa a variável `SOOTH_VAULT` ou o último cofre aberto no sooth (`last_vault` em `~/.config/sooth/config.json`). Também roda como HTTP: `sooth-mcp --http` (padrão `127.0.0.1:8976/mcp`). O servidor relê o cofre a cada chamada (com intervalo mínimo de 2 s), nunca escreve fora do cofre e não toca em `.obsidian`, `.git` e `.trash`.

| Ferramenta | O que faz |
|---|---|
| `vault_info` | Visão geral: contagens, pastas, notas diárias, tags mais usadas, notas recentes |
| `search_notes` | Busca com a sintaxe do Obsidian (`"frase"`, `-excluir`, `tag:#x`, `path:`, `file:`) |
| `read_note` | Nota completa ou uma seção (`#Título`, `#^bloco`), propriedades, links de saída e menções |
| `list_notes` | Notas por pasta ou tag, ordenadas por recentes, nome ou criação |
| `recent_activity` | O que foi criado e editado nos últimos dias, mais as notas diárias do período |
| `related_notes` | Vizinhança no grafo: links até 3 níveis, tags em comum e menções sem link |
| `list_tags` / `notes_with_tag` | Tags com contagem e notas de uma tag (inclui subtags) |
| `create_note` | Cria nota com conteúdo, propriedades e modelo; recusa se já existir |
| `append_to_note` | Acrescenta no fim ou no fim de uma seção (cria o título se faltar) |
| `edit_note` | Substitui um trecho exato (único, ou todos com `replace_all`) |
| `set_properties` | Altera ou remove propriedades do frontmatter |
| `rename_note` | Renomeia ou move atualizando os links do cofre |
| `daily_note` | Nota diária de um dia, criada com o modelo se faltar |
| `remember` | Captura rápida: `- HH:mm texto #tags` em `## Capturas` da nota diária |
| `list_tasks` / `toggle_task` | Tarefas do cofre (com data `📅 AAAA-MM-DD` ou `@{AAAA-MM-DD}`) e marcar/desmarcar |
| `list_recordings` / `get_transcript` | Gravações (dentro e fora do cofre), notas que as citam, se já foram transcritas e o texto da transcrição |
| `recording_screens` | Telas capturadas numa gravação, com o momento e o caminho do arquivo para o assistente abrir |
| `time_report` | O que foi feito dia a dia: tempo por card e projeto e as gravações de cada dia |
| `work_context` | Tudo de cada dia num período: tempo nos cards, gravações com trecho da transcrição, notas editadas e o que cada plugin acrescenta ao dia |
| `list_bookmarks` | Favoritos |
| `unresolved_links` | Links para notas que ainda não existem (ideias pendentes) |


Plugins também acrescentam ferramentas ao `sooth-mcp` (veja `../sooth-plugins/README.md`). Plugins desligados em Ajustes > Plugins ficam de fora. `vault_info` mostra quais plugins e conexões estão disponíveis e os erros de cada um.

Ferramentas de desenho: `read_drawing` devolve os elementos de um desenho Excalidraw (tipo, posição, tamanho, rótulo e ligações das setas) e `edit_drawing` aplica operações de alto nível (adicionar forma com rótulo, ligar formas com seta reta, curva ou em cotovelo, atualizar e apagar), gravando no formato do plugin do Obsidian. O formato fica no crate `excalidraw-format`, compartilhado com o plugin.
## Atalhos

| Atalho | Ação |
|---|---|
| Ctrl+O / Ctrl+P | Troca rápida / paleta de comandos |
| Ctrl+N / Ctrl+Shift+D | Nova nota / nota de hoje |
| Ctrl+Shift+F / Ctrl+F | Busca global / buscar na nota |
| Ctrl+E | Alternar edição e leitura |
| Ctrl+W / Ctrl+Shift+T | Fechar aba / reabrir |
| Ctrl+Tab, Ctrl+1..9 | Trocar de aba |
| Alt+← / Alt+→ | Voltar / avançar |
| Ctrl+Shift+A | Assistente |
| Ctrl+G | Grafo |
| Ctrl+Shift+R / Ctrl+Shift+K | Gravar / marcador |
| Ctrl+Shift+S | Sincronizar (git) |
| Ctrl+Shift+M / Ctrl+Shift+P | Commit / push (git) |
| F2 / Alt+T | Renomear / inserir modelo |
| Ctrl+, | Ajustes |

## Instalar a partir do release

Baixe `sooth-<versão>-linux-x86_64.tar.gz` em [Releases](https://github.com/pstwh/sooth-new/releases), extraia e rode `./install.sh` (instala em `~/.local`; `./install.sh --uninstall` remove). Também dá para rodar direto da pasta com `./bin/sooth`. Os binários são compilados no Debian 11 e funcionam em distros com glibc 2.31 ou mais nova: Ubuntu 20.04+, Debian 11+, Fedora 32+, Arch/Manjaro. Precisa do PulseAudio ou do PipeWire com `pipewire-pulse` para gravar.

A captura de tela no Wayland é opcional e precisa da biblioteca do PipeWire (`libpipewire-0.3`) e do `xdg-desktop-portal`. O sooth não depende da `libpipewire`: ele carrega a `libsoothpw.so` (instalada em `~/.local/lib/sooth/`) só quando vai capturar a tela no Wayland. Sem a `libpipewire` o app abre normalmente e Ajustes > Áudio avisa que a captura de tela está indisponível. No X11 e no Windows a captura não usa o PipeWire.

## Build

Requer Rust 1.88+, cmake, `git` e, no Linux, `libpulse`, `libpipewire-0.3` e `clang` (para compilar a `libsoothpw.so` da captura de tela no Wayland; o executável `sooth` não fica ligado à `libpipewire`).

```bash
make build          # app, sooth-asr-server e plugins (um único workspace Cargo)
make run VAULT=~/Documentos/MeuCofre
make test
make install        # ~/.local/bin, plugins em ~/.local/share/sooth/plugins, libsoothpw.so em ~/.local/lib/sooth, atalho .desktop
make dist           # dist/sooth-<versão>-linux-x86_64.tar.gz com install.sh (RELEASE=pasta dos binários)
make release        # compila no Docker (Debian 11, glibc 2.31) e gera o make dist
make smoke          # testa o pacote no Docker (ubuntu:22.04 sem libpipewire; SMOKE_IMAGE=ubuntu:20.04)
```

Compile sempre o workspace inteiro (`make build` ou `cargo build --release --workspace`). Compilar só `-p sooth` muda os metadados do egui em relação aos plugins e o app passa a recusá-los (Ajustes > Plugins mostra o motivo).

## Estrutura

```
sooth/crates/
  sooth-app/         app egui: editor, leitura, explorador, busca, grafo, painéis, ajustes, gravação, sync
  sooth-api/         contrato dos plugins e kit visual compartilhado (tema, widgets, ícones)
  sooth-vault/       índice do cofre: parser, links, backlinks, tags, busca, renomear com atualização de links, configs do Obsidian
  sooth-sync/        sincronização git compatível com o obsidian-git
  sooth-audio/       captura, mixer, detecção de microfone em uso e player (da aplicação legada)
  sooth-screen/      captura de tela durante as gravações: X11, Wayland (portal + PipeWire) e Windows (da aplicação legada)
  sooth-pipewire/    libsoothpw.so: stream do PipeWire da captura no Wayland, carregada em tempo de execução
  sooth-recordings/  gravações fora do cofre: sessões, links sooth://recording e transcrições
  sooth-time/        registro de tempo dos cards (.sooth/time) e resumos por dia
  oggopus/           OGG Opus e forma de onda (da aplicação legada)
  sooth-transcribe/  cliente do servidor de transcrição e servidor local
  sooth-asr-server/  servidor de transcrição (llama.cpp + Qwen3-ASR)
  sooth-mcp/         servidor MCP do cofre (stdio ou HTTP), ferramentas dos plugins e gateway para as conexões
  sooth-tools/       contrato das ferramentas MCP dos plugins (ABI em C com JSON, sem depender do egui)
  mcp-server/        protocolo MCP compartilhado (JSON-RPC sobre stdio ou POST /mcp)
  mcp-client/        cliente MCP (stdio e HTTP) do gateway e do teste de conexões

```

Dados do app em `~/.config/sooth/config.json` (cofres recentes, tema, áudio, token) e `~/.local/share/sooth/` (estado das abas por cofre, cache de forma de onda, plugins instalados). Dentro do cofre o sooth só cria `.sooth/` (configuração de sync e dados de plugins) e `.trash/`.

## Limitações conhecidas

- Matemática LaTeX aparece como texto, sem renderização.
- Áudios que não são OGG Opus (por exemplo os `.webm` do gravador do Obsidian) tocam no player do sistema e ainda não são transcritos.
- PDFs e vídeos abrem no app padrão do sistema.
