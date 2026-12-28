#!/bin/sh
# Arma target/bundle/eq-app.dmg: la app, con el driver dentro
set -eu
cd "$(dirname "$0")/.."

scripts/build-driver.sh
scripts/check-driver.sh
cargo build --release -p eq-app

folder=target/bundle/dmg
app="$folder/eq-app.app"
rm -rf "$folder"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp app/bundle/Info.plist "$app/Contents/Info.plist"
cp -R app/bundle/*.lproj "$app/Contents/Resources/"
cp target/release/eq-app "$app/Contents/MacOS/eq-app"
cp -R target/bundle/eq-app.driver "$app/Contents/Resources/"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$folder/Applications"
hdiutil create -quiet -ov -volname eq-app -srcfolder "$folder" -format UDZO target/bundle/eq-app.dmg
# Sin esto, Spotlight muestra una segunda eq-app
rm -rf "$folder"
echo "Listo: target/bundle/eq-app.dmg"
