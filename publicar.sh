#!/usr/bin/env bash
# Gera o instalador da versão em Cargo.toml e publica como Release no GitHub.
# Uso: ./publicar.sh "Notas da versão"
set -euo pipefail
cd "$(dirname "$0")"
REPO=JulianoCruzolini/trocartela
VER=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
NOTAS=${1:-"Versão $VER"}
cargo build --release --target x86_64-pc-windows-gnu
makensis -V2 -DVERSAO="$VER" setup/trocartela.nsi
git push origin HEAD
ID=$(gh api "repos/$REPO/releases" -f tag_name="v$VER" -f target_commitish="$(git rev-parse HEAD)" \
      -f name="TrocarTela $VER" -f body="$NOTAS" --jq .id)
curl -sSf -X POST -H "Authorization: Bearer $(gh auth token)" -H "Content-Type: application/octet-stream" \
  --data-binary @setup/TrocarTela-Instalador.exe \
  "https://uploads.github.com/repos/$REPO/releases/$ID/assets?name=TrocarTela-Instalador.exe" >/dev/null
echo "Publicado: https://github.com/$REPO/releases/tag/v$VER"
