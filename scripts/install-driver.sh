#!/bin/sh
# Instala el driver ya compilado. Reinicia el audio del sistema.
set -eu
cd "$(dirname "$0")/.."

source=target/bundle/eq-app.driver
target=/Library/Audio/Plug-Ins/HAL/eq-app.driver
codesign --verify --strict "$source"

sudo rm -rf "$target"
sudo cp -R "$source" "$target"
sudo chown -R root:wheel "$target"
sudo killall coreaudiod
echo "Instalado: $target"
