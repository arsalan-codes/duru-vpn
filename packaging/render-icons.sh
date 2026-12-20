#!/usr/bin/env bash
# Export the Duru VPN mark using Inkscape and ImageMagick.
set -euo pipefail
cd "$(dirname "$0")/.."
src=ui/public/logo.svg
icons=ui/src-tauri/icons
res=ui/src-tauri/gen/android/app/src/main/res
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
render() {
  inkscape "$1" --export-width="$2" --export-filename="$work/render.png"
  convert "$work/render.png" -strip "PNG32:$3"
}
for size in 32 128; do render "$src" "$size" "$icons/${size}x$size.png"; done
render "$src" 64 packaging/duru-vpn-64.png
render "$src" 256 "$icons/128x128@2x.png"
render "$src" 512 "$icons/icon.png"
convert "$icons/icon.png" -define icon:auto-resize=256,128,64,48,32,16 "$icons/icon.ico"
# Keep the entire glyph inside the adaptive icon safe circle.
sed -e '/id="tile"/d' -e 's/id="mark"/id="mark" transform="translate(36 36) scale(.71875)"/' "$src" > "$work/foreground.svg"
sed 's/rx="57"/rx="128"/' "$src" > "$work/round.svg"
for spec in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
  dir="$res/mipmap-${spec%:*}"
  size=${spec#*:}
  render "$src" "$size" "$dir/ic_launcher.png"
  render "$work/round.svg" "$size" "$dir/ic_launcher_round.png"
  render "$work/foreground.svg" "$((size*9/4))" "$dir/ic_launcher_foreground.png"
done
