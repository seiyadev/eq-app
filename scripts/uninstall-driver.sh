#!/bin/sh
# Quita el driver. Reinicia el audio del sistema.
set -eu

sudo rm -rf /Library/Audio/Plug-Ins/HAL/eq-app.driver
sudo killall coreaudiod
echo "Driver desinstalado"
