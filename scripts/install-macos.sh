#!/bin/sh
# Compila Keyward en release, arma Keyward.app y la instala en /Applications.
set -eu

cd "$(dirname "$0")/.."

app=target/bundle/Keyward.app
dest=/Applications/Keyward.app

cargo build --release --locked --target-dir target
version=$(cargo pkgid | sed 's/.*[#@]//')

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/keyward "$app/Contents/MacOS/keyward"
cp assets/Keyward.icns licenses/GPUI-APACHE-2.0.txt licenses/INTER-OFL.txt \
    "$app/Contents/Resources/"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>Keyward</string>
    <key>CFBundleDisplayName</key>
    <string>Keyward</string>
    <key>CFBundleIdentifier</key>
    <string>com.keyward.app</string>
    <key>CFBundleExecutable</key>
    <string>keyward</string>
    <key>CFBundleIconFile</key>
    <string>Keyward</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>$version</string>
    <key>CFBundleVersion</key>
    <string>$version</string>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.developer-tools</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
PLIST

plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"

# Se borra antes de copiar: sobrescribir el binario en sitio puede cerrar una instancia abierta.
rm -rf "$dest"
ditto "$app" "$dest"
codesign --verify --strict "$dest"

echo "Keyward $version instalado en $dest. Si estaba abierta, ciérrala y vuelve a abrirla."
