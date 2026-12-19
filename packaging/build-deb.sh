#!/usr/bin/env bash
# Build the static binary and package it: packaging/build-deb.sh [amd64|arm64]
# See docs/PACKAGING.md for the supported variables.
set -euo pipefail

cd "$(dirname "$0")/.."
PKG=monknux-file-explorer

case "${1:-${ARCH:-$(dpkg --print-architecture)}}" in
    amd64|x86_64) DEB_ARCH=amd64; TARGET=x86_64-unknown-linux-musl ;;
    arm64|aarch64) DEB_ARCH=arm64; TARGET=aarch64-unknown-linux-musl ;;
    *) echo "ERROR: unsupported architecture (expected amd64 or arm64)" >&2; exit 1 ;;
esac

VERSION="$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)"
if COMMIT="$(git rev-parse --short=8 HEAD 2>/dev/null)"; then
    if [ "$(git describe --tags --exact-match 2>/dev/null || true)" != "v${VERSION}" ]; then
        VERSION="${VERSION}+git$(git show -s --format=%cd --date=format:%Y%m%d HEAD).${COMMIT}"
    fi
    SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git show -s --format=%ct HEAD)}"
fi
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(date +%s)}"

CARGO_ARGS=(build --release --locked --target "$TARGET")
if [ "${CARGO_OFFLINE:-0}" = 1 ]; then
    CARGO_ARGS+=(--offline)
fi
cargo "${CARGO_ARGS[@]}"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
DOC="$STAGE/usr/share/doc/$PKG"
install -Dm755 "${CARGO_TARGET_DIR:-target}/$TARGET/release/monknux" "$STAGE/usr/bin/monknux"
install -d "$STAGE/usr/share/man/man1" "$DOC" "$STAGE/DEBIAN"
gzip -9nc man/monknux.1 > "$STAGE/usr/share/man/man1/monknux.1.gz"
gzip -9nc CHANGELOG.md > "$DOC/changelog.gz"
gzip -9nc THIRD-PARTY-LICENSES.txt > "$DOC/THIRD-PARTY-LICENSES.txt.gz"
{
    echo "Source: https://github.com/monkeyweb-orion/monknux-file-explorer"
    echo "Bundled components: see THIRD-PARTY-LICENSES.txt.gz in this folder."
    echo
    cat LICENSE
} > "$DOC/copyright"

cat > "$STAGE/DEBIAN/control" <<EOF
Package: $PKG
Version: $VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Maintainer: Fernando Rodrigues <fernando@monkey.eng.br>
Installed-Size: $(du -k --apparent-size -s "$STAGE/usr" | cut -f1)
Suggests: poppler-utils
Homepage: https://github.com/monkeyweb-orion/monknux-file-explorer
Description: terminal file explorer with document preview
 Browse folders as a tree, icons or list, preview source code, Markdown,
 JSON, YAML, logs, PDF and office documents, search by name or content, and
 manage, compress and extract files from a bare TTY, a terminal emulator or
 SSH.
 .
 The command is monknux. The interface is in Brazilian Portuguese.
EOF

find "$STAGE" -type d -exec chmod 755 {} +
find "$STAGE/usr/share" "$STAGE/DEBIAN" -type f -exec chmod 644 {} +
find "$STAGE" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +

OUT="${OUT_DEB:-dist/${PKG}_${VERSION}_${DEB_ARCH}.deb}"
mkdir -p "$(dirname "$OUT")"
# xz: unlike zstd, every Debian and Ubuntu release can read it.
dpkg-deb --root-owner-group -Zxz --build "$STAGE" "$OUT"
