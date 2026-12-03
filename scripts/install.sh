#!/bin/sh
# Descarga la última versión publicada de Keyward y la instala en /Applications.
#
#   curl -fsSL https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.sh | sh
#
# KEYWARD_VERSION=v0.3.0 elige una versión; KEYWARD_APP_DEST, el destino.
set -eu

fail() {
    echo "Keyward: $1" >&2
    exit 1
}

# Todo va en una función para que una descarga a medias no ejecute nada.
main() {
    repository=${KEYWARD_REPO:-https://github.com/JvilleDev/keyward}
    dest=${KEYWARD_APP_DEST:-/Applications/Keyward.app}

    [ "$(uname -s)" = Darwin ] || fail "este instalador es para macOS. En Windows usa scripts/install.ps1."
    [ "$(uname -m)" = arm64 ] || fail "las versiones publicadas son para Apple Silicon. Compila con scripts/install-macos.sh."
    case $dest in
        *.app) ;;
        *) fail "el destino debe terminar en .app: $dest" ;;
    esac

    asset=Keyward-macos-arm64.zip
    if [ -n "${KEYWARD_VERSION:-}" ]; then
        from="$repository/releases/download/$KEYWARD_VERSION"
    else
        from="$repository/releases/latest/download"
    fi

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT

    echo "==> Descargando Keyward"
    curl -fL --progress-bar -o "$work/$asset" "$from/$asset" ||
        fail "no se pudo descargar $from/$asset"
    curl -fsSL -o "$work/$asset.sha256" "$from/$asset.sha256" ||
        fail "no se pudo descargar la suma de verificación"
    (cd "$work" && shasum -a 256 -c "$asset.sha256" >/dev/null) ||
        fail "la descarga no coincide con su suma de verificación"

    echo "==> Instalando en $dest"
    ditto -x -k "$work/$asset" "$work/app"
    codesign --verify --deep --strict "$work/app/Keyward.app" || fail "la app descargada está dañada"
    staged="${dest%.app}.nueva.app"
    rm -rf "$staged"
    ditto "$work/app/Keyward.app" "$staged"
    rm -rf "$dest"
    mv "$staged" "$dest"

    echo "Keyward instalado en $dest. Si estaba abierta, ciérrala y vuelve a abrirla."
}

main "$@"
