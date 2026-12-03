#!/bin/sh
# Descarga la última versión publicada de Keyward, la compila en este Mac y la instala.
#
#   curl -fsSL https://raw.githubusercontent.com/JvilleDev/keyward/main/scripts/install.sh | sh
#
# KEYWARD_VERSION=v0.2.0 elige una versión; KEYWARD_APP_DEST, el destino.
set -eu

fail() {
    echo "Keyward: $1" >&2
    exit 1
}

# Todo va en una función para que una descarga a medias no ejecute nada.
main() {
    repository=${KEYWARD_REPO:-https://github.com/JvilleDev/keyward}
    # La misma carpeta que usa la app, así su primera actualización no empieza de cero.
    source="$HOME/Library/Caches/Keyward/source"
    PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"
    export PATH

    [ "$(uname -s)" = Darwin ] || fail "solo funciona en macOS."
    xcode-select --print-path >/dev/null 2>&1 ||
        fail "faltan las herramientas de Xcode. Ejecuta: xcode-select --install"
    command -v cargo >/dev/null 2>&1 ||
        fail "no se encontró Rust. Instálalo desde https://rustup.rs"
    xcrun --sdk macosx metal --version >/dev/null 2>&1 ||
        fail "falta el compilador de Metal. Instala Xcode y ejecuta: xcodebuild -downloadComponent MetalToolchain"

    tag=${KEYWARD_VERSION:-$(
        git ls-remote --tags --refs -- "$repository" |
            sed -n 's#.*refs/tags/\(v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$#\1#p' |
            sort -t. -k1.2,1n -k2,2n -k3,3n |
            tail -n 1
    )}
    [ -n "$tag" ] || fail "no se encontró ninguna versión publicada en $repository"

    echo "==> Descargando Keyward $tag en $source"
    mkdir -p "$source"
    [ -d "$source/.git" ] || git -C "$source" init --quiet
    git -C "$source" fetch --depth 1 --no-tags --force -- "$repository" "refs/tags/$tag"
    git -C "$source" checkout --quiet --force --detach FETCH_HEAD
    git -C "$source" clean --quiet --force -d

    /bin/sh "$source/scripts/install-macos.sh"
}

main "$@"
