#!/usr/bin/env bash
# Build the static binary and package it as an RPM: packaging/build-rpm.sh [amd64|arm64]
# Needs rpmbuild (package rpm on Debian and Ubuntu, rpm-build on Fedora).
# See docs/PACKAGING.md for the supported variables.
set -euo pipefail

cd "$(dirname "$0")/.."
# shellcheck source=packaging/common.sh
. packaging/common.sh
set_arch "${1:-}"
set_version
command -v rpmbuild >/dev/null || { echo "ERROR: rpmbuild not found (install rpm or rpm-build)" >&2; exit 1; }
build_binary

# A tagged release is release 1; a snapshot sorts after it: 1.git20261222.abcdef12
RELEASE="1${SNAPSHOT:+.${SNAPSHOT}}"

TOP="$(mktemp -d)"
trap 'rm -rf "$TOP"' EXIT
FILES="$TOP/files"
install -Dm755 "$BIN" "$FILES/monknux"
gzip -9nc man/monknux.1 > "$FILES/monknux.1.gz"
cp LICENSE THIRD-PARTY-LICENSES.txt README.md CHANGELOG.md "$FILES/"

cat > "$TOP/monknux.spec" <<EOF
Name:           $PKG
Version:        $VERSION
Release:        $RELEASE
Summary:        Terminal file explorer with document preview
License:        MIT
URL:            $HOMEPAGE
Packager:       $MAINTAINER
Suggests:       poppler-utils

%description
$DESCRIPTION

%{!?_licensedir:%global _licensedir %{_datadir}/licenses}

%install
install -Dm755 $FILES/monknux %{buildroot}%{_bindir}/monknux
install -Dm644 $FILES/monknux.1.gz %{buildroot}%{_mandir}/man1/monknux.1.gz
install -Dm644 -t %{buildroot}%{_licensedir}/%{name} $FILES/LICENSE $FILES/THIRD-PARTY-LICENSES.txt
install -Dm644 -t %{buildroot}%{_docdir}/%{name} $FILES/README.md $FILES/CHANGELOG.md

%files
%license %{_licensedir}/%{name}/LICENSE
%license %{_licensedir}/%{name}/THIRD-PARTY-LICENSES.txt
%doc %{_docdir}/%{name}/README.md
%doc %{_docdir}/%{name}/CHANGELOG.md
%{_bindir}/monknux
%{_mandir}/man1/monknux.1.gz
EOF

# The binary is already built and stripped, possibly for another architecture:
# skip the host's strip, debuginfo and post-install steps.
rpmbuild -bb "$TOP/monknux.spec" \
    --target "$RPM_ARCH" \
    --define "_topdir $TOP/rpmbuild" \
    --define "debug_package %{nil}" \
    --define "__os_install_post %{nil}" \
    --define "_build_id_links none" \
    --define "_binary_payload w9.xzdio" \
    --define "use_source_date_epoch_as_buildtime 1" \
    --define "clamp_mtime_to_source_date_epoch 1" \
    --define "_buildhost reproducible" \
    --quiet

OUT="${OUT_RPM:-dist/${PKG}-${VERSION}-${RELEASE}.${RPM_ARCH}.rpm}"
mkdir -p "$(dirname "$OUT")"
cp "$TOP/rpmbuild/RPMS/$RPM_ARCH/"*.rpm "$OUT"
echo "$OUT"
