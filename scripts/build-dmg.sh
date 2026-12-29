#!/bin/sh
# Arma target/bundle/eq-app.dmg: la app, con el driver dentro
set -eu
cd "$(dirname "$0")/.."

scripts/build-icons.sh
scripts/build-driver.sh
scripts/check-driver.sh
cargo build --release -p eq-app

folder=target/bundle/dmg
app="$folder/eq-app.app"
rm -rf "$folder"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp app/bundle/Info.plist "$app/Contents/Info.plist"
cp -R app/bundle/*.lproj "$app/Contents/Resources/"
cp target/bundle/icons/AppIcon.icns "$app/Contents/Resources/"
cp target/release/eq-app "$app/Contents/MacOS/eq-app"
cp -R target/bundle/eq-app.driver "$app/Contents/Resources/"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$folder/Applications"
cp target/bundle/icons/background.tiff "$folder/.background.tiff"
# Posición de los íconos y fondo; se creó una vez con dmgbuild
cp assets/dmg.DS_Store "$folder/.DS_Store"
cp target/bundle/icons/AppIcon.icns "$folder/.VolumeIcon.icns"

# El ícono del disco solo se puede activar con la imagen montada
draft=target/bundle/draft.dmg
mount=target/bundle/mount
mkdir -p "$mount"
hdiutil create -quiet -ov -volname eqApp -srcfolder "$folder" -format UDRW "$draft"
hdiutil attach -quiet -nobrowse -mountpoint "$mount" "$draft"
SetFile -a C "$mount"
hdiutil detach -quiet "$mount"
hdiutil convert -quiet -ov "$draft" -format UDZO -o target/bundle/eq-app.dmg
rm "$draft"
rmdir "$mount"
# Sin esto, Spotlight muestra una segunda eq-app
rm -rf "$folder"
echo "Listo: target/bundle/eq-app.dmg"
