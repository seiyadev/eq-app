#!/bin/sh
# Carga el driver compilado con los headers de Apple, sin instalarlo
set -eu
cd "$(dirname "$0")/.."

clang -Wall -Wno-deprecated-declarations driver/tests/host.c \
    -framework CoreFoundation -framework CoreAudio -o target/bundle/host
target/bundle/host target/bundle/eq-app.driver
