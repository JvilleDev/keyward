#!/bin/sh
# Compila Keyward en release y arma target/bundle/Keyward.app, firmada ad hoc.
set -eu

cd "$(dirname "$0")/.."

app=target/bundle/Keyward.app

echo "==> Compilando (la primera vez tarda varios minutos)"
cargo build --release --locked --target-dir target
version=$(cargo pkgid | sed 's/.*[#@]//')

echo "==> Armando $version"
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
