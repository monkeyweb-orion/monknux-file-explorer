#!/usr/bin/env bash
# Build the static binary and package it: packaging/build-deb.sh [amd64|arm64]
# See docs/PACKAGING.md for the supported variables.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=packaging/common.sh
. packaging/common.sh
set_arch "${1:-${ARCH:-$(dpkg --print-architecture)}}"
set_version
build_binary

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
DOC="$STAGE/usr/share/doc/$PKG"
install -Dm755 "$BIN" "$STAGE/usr/bin/monknux"
install -d "$STAGE/usr/share/man/man1" "$DOC" "$STAGE/DEBIAN"
gzip -9nc man/monknux.1 > "$STAGE/usr/share/man/man1/monknux.1.gz"
gzip -9nc CHANGELOG.md > "$DOC/changelog.gz"
gzip -9nc THIRD-PARTY-LICENSES.txt > "$DOC/THIRD-PARTY-LICENSES.txt.gz"
{
    echo "Source: $HOMEPAGE"
    echo "Bundled components: see THIRD-PARTY-LICENSES.txt.gz in this folder."
    echo
    cat LICENSE
} > "$DOC/copyright"

# Continuation lines of a Debian description start with a space.
LONG_DESCRIPTION=" ${DESCRIPTION//$'\n'/$'\n' }"
cat > "$STAGE/DEBIAN/control" <<EOF
Package: $PKG
Version: $FULL_VERSION
Section: utils
Priority: optional
Architecture: $DEB_ARCH
Maintainer: $MAINTAINER
Installed-Size: $(du -k --apparent-size -s "$STAGE/usr" | cut -f1)
Suggests: poppler-utils
Homepage: $HOMEPAGE
Description: $SUMMARY
$LONG_DESCRIPTION
EOF

find "$STAGE/usr/share" "$STAGE/DEBIAN" -type f -exec chmod 644 {} +
normalize_tree "$STAGE"

OUT="${OUT_DEB:-dist/${PKG}_${FULL_VERSION}_${DEB_ARCH}.deb}"
mkdir -p "$(dirname "$OUT")"
# xz: unlike zstd, every Debian and Ubuntu release can read it.
dpkg-deb --root-owner-group -Zxz --build "$STAGE" "$OUT"
