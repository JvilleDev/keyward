#!/bin/sh
# Deja en target/dist lo que una versión publica para macOS: la app comprimida y su suma.
set -eu

cd "$(dirname "$0")/.."

case $(uname -m) in
    arm64) asset=Keyward-macos-arm64.zip ;;
    *) asset=Keyward-macos-x86_64.zip ;;
esac

/bin/sh scripts/bundle-macos.sh

echo "==> Empaquetando $asset"
mkdir -p target/dist
rm -f "target/dist/$asset"
ditto -c -k --keepParent target/bundle/Keyward.app "target/dist/$asset"
(cd target/dist && shasum -a 256 "$asset" > "$asset.sha256")
