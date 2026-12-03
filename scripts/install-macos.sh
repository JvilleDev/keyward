#!/bin/sh
# Compila Keyward desde este código y la instala en /Applications.
# KEYWARD_APP_DEST cambia el destino. Las copias 0.2 se actualizan ejecutando este
# script, así que debe seguir aquí; las líneas «==> » son los pasos que muestran.
set -eu

cd "$(dirname "$0")/.."

app=target/bundle/Keyward.app
dest=${KEYWARD_APP_DEST:-/Applications/Keyward.app}
staged="${dest%.app}.nueva.app"

case $dest in
    *.app) ;;
    *) echo "El destino debe terminar en .app: $dest" >&2; exit 1 ;;
esac

/bin/sh scripts/bundle-macos.sh

echo "==> Instalando"
# La copia nueva se completa al lado antes de quitar la anterior. Se reemplaza el
# directorio, no el binario en sitio: sobrescribirlo puede cerrar una instancia abierta.
rm -rf "$staged"
ditto "$app" "$staged"
codesign --verify --strict "$staged"
rm -rf "$dest"
mv "$staged" "$dest"

echo "Keyward instalado en $dest. Si estaba abierta, ciérrala y vuelve a abrirla."
