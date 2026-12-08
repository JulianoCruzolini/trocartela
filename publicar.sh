#!/usr/bin/env bash
# Publica a versão que está em Cargo.toml: cria a tag vX.Y.Z e envia ao GitHub.
# O GitHub Actions (.github/workflows/release.yml) compila, gera o instalador e cria a Release.
# Uso: ./publicar.sh "Notas da versão"
set -euo pipefail
cd "$(dirname "$0")"
VER=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
git tag -a "v$VER" -m "${1:-TrocarTela $VER}"
git push origin HEAD "v$VER"
echo "Enviado v$VER. Acompanhe em https://github.com/JulianoCruzolini/trocartela/actions"
