#!/bin/sh
# Genera desde assets/*.svg los íconos y el fondo del .dmg en target/bundle/icons
set -eu
cd "$(dirname "$0")/.."

out=target/bundle/icons
set_folder="$out/AppIcon.iconset"
rm -rf "$out"
mkdir -p "$set_folder"

png() { # origen, alto, ancho, destino
	sips -s format png -z "$2" "$3" "$1" --out "$4" >/dev/null
}

for size in 16 32 128 256 512; do
	for scale in 1 2; do
		pixels=$((size * scale))
		# En tamaños mínimos los detalles se pierden: hay un dibujo simplificado
		source=assets/icon.svg
		[ "$pixels" -le 64 ] && source=assets/icon-small.svg
		suffix=""
		[ "$scale" = 2 ] && suffix="@2x"
		png "$source" "$pixels" "$pixels" "$set_folder/icon_${size}x$size$suffix.png"
	done
done
iconutil --convert icns "$set_folder" --output "$out/AppIcon.icns"

png assets/dmg-background.svg 400 600 "$out/background.png"
png assets/dmg-background.svg 800 1200 "$out/background@2x.png"
tiffutil -cathidpicheck "$out/background.png" "$out/background@2x.png" -out "$out/background.tiff" 2>/dev/null
echo "Listo: $out"
