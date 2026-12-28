#!/bin/sh
# Compila el driver y arma target/bundle/eq-app.driver
set -eu
cd "$(dirname "$0")/.."

cargo build --release -p eq-app-driver

bundle=target/bundle/eq-app.driver
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS"
cp driver/bundle/Info.plist "$bundle/Contents/Info.plist"
cp target/release/libeq_app_driver.dylib "$bundle/Contents/MacOS/eq-app"
codesign --force --sign - "$bundle"
echo "Listo: $bundle"
