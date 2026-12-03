# sooth-plugins

Plugins oficiais do sooth, escritos em Rust. Cada plugin é uma biblioteca dinâmica (`.so` no Linux, `.dll` no Windows) que o sooth carrega da pasta de plugins.

| Plugin | O que faz |
|---|---|
| `excalidraw` | Desenhos Excalidraw dentro do sooth, compatíveis com o plugin Excalidraw do Obsidian (`.excalidraw.md` e `.excalidraw`) |
| `kanban` | Quadros kanban em markdown, compatíveis com o plugin Kanban do Obsidian (`kanban-plugin: board`), com cronômetro por card |
| `canvas` | Quadros infinitos `.canvas`, compatíveis com o Canvas do Obsidian (JSON Canvas) |

## Como um plugin funciona

O contrato fica no crate `sooth-api` (em `../sooth/crates/sooth-api`):

- `Plugin`: o plugin em si. Declara o `Manifest` (id, nome, versão), os tipos de arquivo que abre (`file_handlers`, por sufixo como `.excalidraw.md` ou por chave do frontmatter), comandos da paleta e do menu "Novo", embeds (`![[arquivo]]` dentro das notas), blocos de código, painéis laterais, páginas (`pages` e `page_ui`, abas próprias abertas pela faixa de ícones) e a tela de ajustes.
- `FileView`: a visão de um arquivo aberto numa aba. Recebe a `Ui` do egui a cada quadro, informa se tem alterações (`is_dirty`), salva (`save`), recarrega quando o arquivo muda fora (`file_changed`) e pode tratar comandos (`command`): quando um comando do plugin é executado com uma aba dele ativa, o sooth chama primeiro `FileView::command` e só cai em `Plugin::run_command` se a visão devolver `false`.
- `Host`: o que o sooth oferece ao plugin: ler e gravar arquivos do vault (caminhos relativos à raiz do vault), resolver links `[[...]]`, abrir arquivos, inserir texto na nota ativa, avisos, dados do próprio plugin e as configurações do plugin equivalente do Obsidian (`.obsidian/plugins/<id>/data.json`).
- `sooth_api::theme`, `widgets`, `icons` e `glass`: o mesmo kit visual do app (paleta, fontes, botões, campos, ícones Phosphor), para o plugin ter a cara do sooth.

O plugin exporta seu construtor com a macro:

```rust
use sooth_api::{Manifest, Plugin};

#[derive(Default)]
pub struct MeuPlugin;

impl Plugin for MeuPlugin {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "meu-plugin".into(),
            name: "Meu plugin".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            ..Default::default()
        }
    }
}

sooth_api::export_plugin!(MeuPlugin::default());
```

E o `Cargo.toml` declara a biblioteca como `cdylib` (o `rlib` é opcional, útil para testes) e usa as dependências do workspace:

```toml
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
sooth-api.workspace = true
```

Use sempre o `egui` reexportado (`sooth_api::egui`), nunca uma dependência própria do egui.

## Build

`sooth/` e `sooth-plugins/` são pastas separadas, mas fazem parte de um único workspace Cargo (o `Cargo.toml` na raiz do projeto). Um plugin novo entra na lista `members` desse arquivo.

```bash
make build   # cargo build --release --workspace (app + plugins)
make test
make lint
```

As bibliotecas ficam em `../target/release/` (`libsooth_excalidraw.so` no Linux, `sooth_excalidraw.dll` no Windows), ao lado do executável `sooth`. O app procura plugins na pasta do próprio executável, em `plugins/` ao lado dele, em `~/.local/share/sooth/plugins`, nas pastas configuradas em Ajustes > Plugins e nas da variável `SOOTH_PLUGINS`. Em desenvolvimento, `make run` na raiz já carrega os plugins recém-compilados; `make install` copia tudo para `~/.local`.

## Plugin fora deste repositório

Um plugin pode morar no próprio repositório e ser instalado por Ajustes > Plugins > Instalar plugin (repositório do GitHub ou pasta local). O pacote precisa ser `cdylib`, depender do `sooth-api` deste repositório e exportar o plugin com `sooth_api::export_plugin!`:

```toml
[package]
name = "sooth-meu-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
sooth-api = { git = "https://github.com/pstwh/sooth", tag = "v0.4.6" }
```

Na instalação o sooth copia o pacote para dentro de uma cópia do próprio workspace, aponta as dependências dos crates do sooth (`sooth-api` e os outros de `sooth/crates`) para o código local, remove `[workspace]`, `[profile]` e `[patch]` do pacote e compila tudo com `cargo build --release --workspace`. Dependências com `workspace = true` usam as versões do workspace do sooth. Um repositório pode ter vários plugins: todo pacote `cdylib` que dependa de `sooth-api` (até três pastas de profundidade) é instalado. Se o plugin ativar features novas em crates usados pelo `sooth-api` (por exemplo `serde`), a impressão digital muda e o app recusa o plugin: evite mexer nas features desses crates.

## Ferramentas para o assistente (MCP)

Um plugin também pode dar ferramentas ao `sooth-mcp`, que as oferece ao assistente do sooth e a qualquer cliente MCP conectado a ele. O `sooth-mcp` carrega a mesma biblioteca do plugin, mas só chama funções em C que trocam JSON, então essa parte não depende da compilação do egui. Adicione `sooth-tools` às dependências (`sooth-tools.workspace = true` aqui, ou o git do sooth na mesma tag do `sooth-api` num plugin de fora), implemente `ToolProvider` e exporte com `sooth_tools::export_tools!`:

```rust
use sooth_tools::serde_json::{Value, json};
use sooth_tools::{ToolContext, ToolProvider, read_only, tool};

#[derive(Default)]
struct MinhasFerramentas;

impl ToolProvider for MinhasFerramentas {
    fn id(&self) -> String {
        "meu-plugin".into()
    }

    fn tools(&self) -> Vec<Value> {
        vec![read_only(tool("meu_resumo", "O que esta ferramenta faz", json!({}), &[]))]
    }

    fn call(&mut self, name: &str, args: &Value, context: &ToolContext) -> Result<Value, String> {
        match name {
            "meu_resumo" => Ok(json!({"cofre": context.vault_root})),
            _ => Err(format!("ferramenta desconhecida: {name}")),
        }
    }
}

sooth_tools::export_tools!(MinhasFerramentas);
```

- `id` é o mesmo do `Manifest`: desligar o plugin em Ajustes > Plugins tira as ferramentas também.
- `instructions` (opcional) entra nas instruções do servidor; `work_context` (opcional) devolve `{"days": {"AAAA-MM-DD": {...}}}` e o resultado aparece em cada dia do `work_context` do sooth, sob o `id` do plugin.
- O `sooth-mcp` roda em outro processo, sem o app: guarde o estado em arquivos (no cofre, em `.sooth/plugins/<id>/`, ou no cache) para o app e as ferramentas enxergarem a mesma coisa. Uma ferramenta com o mesmo nome de uma do sooth é ignorada.
- Pânicos dentro de `call` viram erro da ferramenta, mas evite-os mesmo assim.

## Compatibilidade binária

Plugins em Rust compartilham tipos do egui com o app. O egui guarda estilos de widgets, estado de arrastar e soltar e outros dados indexados por `TypeId`, e o `TypeId` de um tipo só é igual entre dois binários quando o crate foi compilado exatamente com os mesmos metadados do Cargo. Na prática: o plugin precisa ser compilado no mesmo workspace e na mesma invocação (`cargo build --release --workspace`) que o app.

O `sooth-api` calcula uma impressão digital da ABI (símbolo `sooth_plugin_abi`) com a versão do `rustc`, as versões do egui e das suas dependências no `Cargo.lock`, o perfil, o tamanho de vários tipos do egui e os `TypeId`s de tipos internos do egui. O app recusa, com uma mensagem em Ajustes > Plugins, qualquer plugin cuja impressão digital não bata, em vez de travar. Depois de atualizar o Rust ou o sooth, recompile tudo junto.

Fontes: o epaint cria as faces de fonte sob demanda e numera cada uma com um contador estático, e cada plugin tem a sua cópia desse contador. Se uma face fosse criada pelo código do plugin, a numeração colidiria com a do app e os textos sairiam com a fonte errada ou com letras faltando. Por isso o app desliga a descoberta de fontes do sistema e carrega todas as famílias de fonte no começo de cada quadro, antes de chamar qualquer plugin. Plugins não devem chamar `ctx.set_fonts` nem `ctx.add_font`; use as famílias do `sooth_api::theme` (`theme::drawing(nome, tamanho)` dá as fontes do Excalidraw: excalifont, virgil, nunito, cascadia, comic-shanns, lilita e liberation-sans).

Plugins não devem entrar em pânico (`panic!`, `unwrap` em dados do usuário): um pânico atravessando a fronteira da biblioteca derruba o app.

## Excalidraw

Abre e edita os desenhos do plugin Excalidraw do Obsidian sem converter nada: `.excalidraw.md` (com `json` ou `compressed-json`) e `.excalidraw`. Campos desconhecidos são preservados ao salvar, e a configuração vem de `.obsidian/plugins/obsidian-excalidraw-plugin/data.json` (sobrescrevível em Ajustes).

O editor tem os atalhos do Excalidraw (V, R, D, O, A, L, P, T, E, H), setas retas, curvas ou em cotovelo que acompanham as formas, guias de alinhamento ao mover, colar e arrastar imagens, desfazer e copiar no formato do Excalidraw. Embeds `![[Desenho.excalidraw]]` aparecem como prévia nas notas.
