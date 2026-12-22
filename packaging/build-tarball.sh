#!/usr/bin/env bash
# Build the static binary and pack it with its manual and licenses:
#   packaging/build-tarball.sh [amd64|arm64]
# The archive works on any Linux distribution. See docs/PACKAGING.md.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=packaging/common.sh
. packaging/common.sh
set_arch "${1:-}"
set_version
build_binary

NAME="monknux-${FULL_VERSION}-linux-${RPM_ARCH}"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ROOT="$STAGE/$NAME"
install -Dm755 "$BIN" "$ROOT/monknux"
install -m644 man/monknux.1 LICENSE THIRD-PARTY-LICENSES.txt README.md CHANGELOG.md "$ROOT/"
cat > "$ROOT/INSTALL.txt" <<'EOF'
monknux is a single static binary. Copy it to a folder in your PATH:

    install -Dm755 monknux ~/.local/bin/monknux
    install -Dm644 monknux.1 ~/.local/share/man/man1/monknux.1

or, for every user:

    sudo install -Dm755 monknux /usr/local/bin/monknux
    sudo install -Dm644 monknux.1 /usr/local/share/man/man1/monknux.1

Optional: install poppler-utils (pdftotext) for better PDF text.
EOF
chmod 644 "$ROOT/INSTALL.txt"
normalize_tree "$STAGE"

OUT="${OUT_TAR:-dist/${NAME}.tar.gz}"
mkdir -p "$(dirname "$OUT")"
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" \
    -C "$STAGE" -cf - "$NAME" | gzip -9n > "$OUT"
echo "$OUT"
