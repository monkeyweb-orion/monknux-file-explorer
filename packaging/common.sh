# Shared by the packaging scripts. Source it from the repository root:
#   . packaging/common.sh
# shellcheck shell=bash
# Variables set here are used by the scripts that source this file.
# shellcheck disable=SC2034

PKG=monknux-file-explorer
HOMEPAGE=https://github.com/monkeyweb-orion/monknux-file-explorer
MAINTAINER="Fernando Rodrigues <fernando@monkey.eng.br>"
SUMMARY="terminal file explorer with document preview"
DESCRIPTION="Browse folders as a tree, icons or list, preview source code, Markdown,
JSON, YAML, logs, PDF and office documents, search by name or content, and
manage, compress and extract files from a bare TTY, a terminal emulator or
SSH. The interface is available in English, Portuguese, Spanish and French.
The command is monknux."

# Sets DEB_ARCH, RPM_ARCH and TARGET from amd64, x86_64, arm64 or aarch64.
set_arch() {
    case "${1:-${ARCH:-$(uname -m)}}" in
        amd64|x86_64) DEB_ARCH=amd64; RPM_ARCH=x86_64; TARGET=x86_64-unknown-linux-musl ;;
        arm64|aarch64) DEB_ARCH=arm64; RPM_ARCH=aarch64; TARGET=aarch64-unknown-linux-musl ;;
        *) echo "ERROR: unsupported architecture (expected amd64 or arm64)" >&2; exit 1 ;;
    esac
}

# Sets VERSION (from Cargo.toml), SNAPSHOT and SOURCE_DATE_EPOCH.
# SNAPSHOT is empty on a commit tagged v$VERSION, otherwise git<date>.<commit>,
# so that later builds sort as upgrades.
set_version() {
    VERSION="$(grep -m1 '^version = ' Cargo.toml | cut -d'"' -f2)"
    SNAPSHOT=""
    if COMMIT="$(git rev-parse --short=8 HEAD 2>/dev/null)"; then
        if [ "$(git describe --tags --exact-match 2>/dev/null || true)" != "v${VERSION}" ]; then
            SNAPSHOT="git$(git show -s --format=%cd --date=format:%Y%m%d HEAD).${COMMIT}"
        fi
        SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git show -s --format=%ct HEAD)}"
    fi
    export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(date +%s)}"
    # Debian and tarball version: 0.1.0 or 0.1.0+git20261222.abcdef12
    FULL_VERSION="${VERSION}${SNAPSHOT:++${SNAPSHOT}}"
}

# Builds the static binary for $TARGET and sets BIN to its path.
# PREBUILT_BIN=path packages an existing binary instead.
build_binary() {
    if [ -n "${PREBUILT_BIN:-}" ]; then
        BIN="$PREBUILT_BIN"
        return
    fi
    local args=(build --release --locked --target "$TARGET")
    if [ "${CARGO_OFFLINE:-0}" = 1 ]; then
        args+=(--offline)
    fi
    cargo "${args[@]}"
    BIN="${CARGO_TARGET_DIR:-target}/$TARGET/release/monknux"
}

# Gives every file in $1 the same timestamp, for reproducible packages.
normalize_tree() {
    find "$1" -type d -exec chmod 755 {} +
    find "$1" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
}
