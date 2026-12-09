# TrocarTela

Mova janelas de uma tela para a outra **sem precisar olhar para elas**, só com o mouse.

- Pare o mouse sobre o ícone de um app na **barra de tarefas** e **gire a rodinha**: a janela
  vai para a outra tela, como **Win + Shift + ← / →** (maximizada continua maximizada,
  minimizada continua minimizada, normal mantém a posição relativa).
- Com duas telas, sempre vai para a outra (lado a lado ou uma em cima da outra). Com mais de duas: rodinha para cima → direita (ou acima), para baixo → esquerda (ou abaixo).
- App **minimizado**: abre já na tela para onde a rodinha girou (para cima → tela de cima ou
  da direita; para baixo → de baixo ou da esquerda).
- **Botões laterais** do mouse sobre o ícone: voltar → esquerda, avançar → direita.
- App com várias janelas: move a usada por último; girar de novo logo em seguida move a próxima.
- Um aviso "→ Tela 2" aparece acima do ícone confirmando.

Opcional (menu da bandeja): **Setas na miniatura**, duas setinhas clicáveis junto da
pré-visualização do app na barra de tarefas.

## Instalar

Baixe o `TrocarTela-Instalador.exe` da [última versão](https://github.com/JulianoCruzolini/trocartela/releases/latest)
e execute. Não precisa de administrador (instala em `%LOCALAPPDATA%\Programs\TrocarTela`),
cria atalho no Menu Iniciar e inicia com o Windows. Para remover: Configurações > Aplicativos.

Como o instalador não tem assinatura digital paga, o Windows pode mostrar "O Windows protegeu
o computador": clique em **Mais informações** > **Executar assim mesmo**.

## Atualização automática

Ao iniciar (depois de 20 s) e a cada 6 horas o app consulta
`api.github.com/repos/JulianoCruzolini/trocartela/releases/latest`. Se a versão publicada for
mais nova que a dele, baixa o `TrocarTela-Instalador.exe` dessa versão e o executa com `/S`
(silencioso): o instalador fecha o app, troca o `.exe` e abre o app de novo.
Também dá para conferir na hora pelo menu **Procurar atualização**.

Para publicar uma versão nova: suba o número em `Cargo.toml` (e em `versao.rc`), gere o
instalador e crie uma Release no GitHub com a tag `vX.Y.Z` e o arquivo
`TrocarTela-Instalador.exe` anexado. O jeito fácil: `./publicar.sh "notas"` cria e envia a tag `vX.Y.Z`, e o GitHub Actions compila, gera o instalador e publica a Release sozinho. Também dá para publicar pelo site: Actions > "Publicar versão" > Run workflow, informando a tag.
**O repositório precisa ser público** para os apps conseguirem consultar as Releases.

## Log

O app grava `%LOCALAPPDATA%\TrocarTela\TrocarTela-log.txt` (menu **Abrir arquivo de log**):
versão do Windows, telas e escalas, barras de tarefas e suas opções, o que o UI Automation
encontra sob o mouse na barra, cada uso da rodinha (app, janelas encontradas, resultado) e
as atualizações.

## Compilar

### No Windows

1. Instale o Rust: <https://rustup.rs> (aceite o padrão, que usa o toolchain MSVC e
   instala o Visual Studio Build Tools se faltar).
2. Na pasta do projeto:

   ```powershell
   cargo build --release
   .\target\release\trocartela.exe
   ```

### No Linux (cross-compile para Windows)

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64      # Debian/Ubuntu
cargo build --release --target x86_64-pc-windows-gnu
# resultado: target/x86_64-pc-windows-gnu/release/trocartela.exe
```

O arquivo `.cargo/config.toml` já aponta o linker `x86_64-w64-mingw32-gcc`.

## Desempenho

- Um gancho de mouse de baixo nível (`WH_MOUSE_LL`) numa thread própria só olha a rodinha
  e os botões laterais; ele só "engole" o evento quando o mouse está sobre um botão de app
  da barra de tarefas. O resto do mouse passa direto.
- Um timer de 60 ms vê onde o mouse está; o UI Automation só é consultado quando o mouse
  está sobre a barra de tarefas e se moveu. Praticamente 0% de CPU.
- Binário de ~430 KB, poucos MB de memória.

## Ajustes no código

Em `src/overlay.rs` (e as medidas da miniatura em `src/thumbs.rs`):

| Constante            | O que faz                                             | Padrão |
|----------------------|-------------------------------------------------------|--------|
| `BASE_W` / `BASE_H`  | Tamanho das setas (a 100% de escala)                  | 64 × 26 |
| `HIDE_DELAY`         | Quanto tempo as setas ficam depois que o mouse sai    | 350 ms |
| `THUMBNAIL_CLASSES`  | Janelas do Windows que mostram as miniaturas          | — |

O Windows 11 não informa o conteúdo das miniaturas. O app descobre, por UI Automation, qual
botão da barra está sob o mouse, calcula onde o Windows desenha cada miniatura (medidas em
`src/thumbs.rs`) e, quando o app tem várias janelas, descobre qual miniatura é de qual
janela comparando imagens reduzidas (`src/capture.rs`).

**Diagnóstico:** crie um arquivo vazio `debug.txt` ao lado do `.exe` e reinicie o app; ele
passa a gravar `trocartela.log` com o que encontra sob o mouse.

Em `src/main.rs`, `TICK_MS` controla a frequência da checagem (padrão 60 ms).

## Limitações conhecidas

- Janelas de programas executados **como administrador** não podem ser movidas por um
  programa comum (proteção do Windows). Para movê-las, execute o TrocarTela como
  administrador também.
- Janelas em tela cheia (vídeo, jogos) são ignoradas de propósito.

## Estrutura

```
src/main.rs       inicialização, instância única, bandeja, menu, timer
src/wheel.rs      rodinha e botões laterais sobre a barra de tarefas, aviso "→ Tela N"
src/update.rs     atualização automática pelas Releases do GitHub (WinHTTP)
src/log.rs        arquivo de log em %LOCALAPPDATA%\TrocarTela
src/diag.rs       dados do PC gravados no log ao iniciar
src/overlay.rs    setas na miniatura (opcional) e detecção do botão sob o mouse
src/thumbs.rs     qual janela é de qual botão; onde ficam as miniaturas
src/capture.rs    comparação de imagens para ordenar as miniaturas
src/uia.rs        UI Automation
src/mover.rs      monitores, vizinho à esquerda/direita, mover a janela (+ testes)
src/icon.rs       ícone reserva desenhado em tempo de execução
src/autostart.rs  "Iniciar com o Windows" (HKCU\...\Run)
assets/app.ico    ícone do app e do instalador
setup/            instalador (NSIS) e LEIA-ME
instalador/uiaccess/  modo antigo com UIAccess (setas dentro da miniatura; exige admin)
publicar.sh       gera e publica uma versão nova no GitHub
```
