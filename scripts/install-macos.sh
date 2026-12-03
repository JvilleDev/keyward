#!/bin/sh
# Compila Keyward en release, arma Keyward.app y la instala en /Applications.
# KEYWARD_APP_DEST cambia el destino; las actualizaciones lo usan para reemplazar
# la app desde la que se lanzan. Las líneas «==> » son los pasos que muestran.
set -eu

cd "$(dirname "$0")/.."

app=target/bundle/Keyward.app
dest=${KEYWARD_APP_DEST:-/Applications/Keyward.app}
staged="${dest%.app}.nueva.app"

case $dest in
    *.app) ;;
    *) echo "El destino debe terminar en .app: $dest" >&2; exit 1 ;;
esac

echo "==> Compilando (la primera vez tarda varios minutos)"
cargo build --release --locked --target-dir target
version=$(cargo pkgid | sed 's/.*[#@]//')

echo "==> Instalando $version"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/keyward "$app/Contents/MacOS/keyward"
cp assets/Keyward.icns LICENSE licenses/*.txt "$app/Contents/Resources/"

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

# La copia nueva se completa al lado antes de quitar la anterior. Se reemplaza el
# directorio, no el binario en sitio: sobrescribirlo puede cerrar una instancia abierta.
rm -rf "$staged"
ditto "$app" "$staged"
codesign --verify --strict "$staged"
rm -rf "$dest"
mv "$staged" "$dest"

echo "Keyward $version instalado en $dest. Si estaba abierta, ciérrala y vuelve a abrirla."
