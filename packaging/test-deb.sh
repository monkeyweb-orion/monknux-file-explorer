#!/usr/bin/env bash
# Install, run and remove a package: packaging/test-deb.sh FILE.deb
# Changes the system it runs on: use a disposable Debian container, as root.
set -euo pipefail

DEB="${1:?usage: packaging/test-deb.sh FILE.deb}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

fail() { echo "ERROR: $*" >&2; exit 1; }

# Runs monknux on a pseudo-terminal: screen FILE ARGUMENTS KEYS...
# The caller checks the result: keys sent after the program quits fail here.
screen() {
    local out="$1" args="$2"
    shift 2
    {
        sleep 2
        for key in "$@"; do printf '%b' "$key"; sleep 1; done
    } | TERM=linux timeout 30 script -qec "stty rows 24 cols 80; monknux --lang en $args" "$out" >/dev/null || true
}

dpkg -i "$DEB"
VERSION="$(dpkg-deb -f "$DEB" Version)"
test "$(monknux --version)" = "monknux ${VERSION%%+*}" || fail "unexpected version"

echo "==> Interface"
mkdir "$TMP/folder"
echo hello > "$TMP/folder/visible.txt"
screen "$TMP/screen" "$TMP/folder" q
grep -aq 'visible.txt' "$TMP/screen" || fail "the folder was not drawn"

echo "==> Copy made by root of another user's setuid program"
mkdir "$TMP/other"
cp /bin/true "$TMP/other/prog"
chown nobody "$TMP/other/prog"
chmod 4755 "$TMP/other/prog"
screen "$TMP/screen" "$TMP/other/prog" '\t' '\x03' '\x16' q q
test -f "$TMP/other/prog (copy)" || fail "the copy was not made"
test ! -u "$TMP/other/prog (copy)" || fail "the copy is setuid root"

dpkg -r monknux-file-explorer
test ! -e /usr/bin/monknux || fail "the binary was not removed"
echo "==> OK: $(basename "$DEB")"
