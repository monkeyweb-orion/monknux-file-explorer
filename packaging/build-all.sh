#!/usr/bin/env bash
# Build every release artifact into dist/: .deb, .rpm, .tar.gz and the bare
# static binary for each architecture, plus SHA256SUMS.
#   packaging/build-all.sh [amd64] [arm64]     (default: both)
# Without rpmbuild the RPMs are skipped with a warning, unless REQUIRE_RPM=1.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=packaging/common.sh
. packaging/common.sh
set_version

ARCHES=("$@")
[ ${#ARCHES[@]} -gt 0 ] || ARCHES=(amd64 arm64)

rm -rf dist
mkdir -p dist
for arch in "${ARCHES[@]}"; do
    set_arch "$arch"
    packaging/build-deb.sh "$arch"
    packaging/build-tarball.sh "$arch"
    if command -v rpmbuild >/dev/null; then
        packaging/build-rpm.sh "$arch"
    elif [ "${REQUIRE_RPM:-0}" = 1 ]; then
        echo "ERROR: rpmbuild not found" >&2
        exit 1
    else
        echo "WARNING: rpmbuild not found, skipping the $arch RPM" >&2
    fi
    cp "${CARGO_TARGET_DIR:-target}/$TARGET/release/monknux" "dist/monknux-${FULL_VERSION}-linux-${RPM_ARCH}"
done

(cd dist && sha256sum -- * > SHA256SUMS)
ls -l dist
