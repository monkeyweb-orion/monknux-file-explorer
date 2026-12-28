# Packaging

Every release provides, for x86_64 and ARM64 (`<arch>` is `amd64` or `arm64` for Debian,
`x86_64` or `aarch64` elsewhere):

| Artifact | Name |
|----------|------|
| Debian package | `monknux-file-explorer_<version>_<arch>.deb` |
| RPM package | `monknux-file-explorer-<version>-<release>.<arch>.rpm` |
| Archive for any distribution | `monknux-<version>-linux-<arch>.tar.gz` |
| Bare static binary | `monknux-<version>-linux-<arch>` |
| Checksums | `SHA256SUMS` |

The packages are named `monknux-file-explorer` and install the command `monknux`.

## Build

Requirements: Rust 1.89 or newer, the musl target for each architecture, `dpkg-deb` for
the Debian package and `rpmbuild` for the RPM (package `rpm` on Debian and Ubuntu,
`rpm-build` on Fedora).

```sh
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
packaging/build-all.sh             # everything, both architectures, into dist/
packaging/build-all.sh amd64       # one architecture
```

Each format also has its own script, taking `amd64` or `arm64`:

| Script | Result |
|--------|--------|
| `packaging/build-deb.sh` | Debian package |
| `packaging/build-rpm.sh` | RPM package |
| `packaging/build-tarball.sh` | `.tar.gz` with the binary, manual page, licenses and `INSTALL.txt` |
| `packaging/build-all.sh` | All of the above plus the bare binaries and `SHA256SUMS`. Empties `dist/` first |

Either architecture builds on an x86_64 or ARM64 host, because the bundled `rust-lld` does
the linking. `build-all.sh` skips the RPMs with a warning when `rpmbuild` is missing.

| Variable | Effect |
|----------|--------|
| `OUT_DEB`, `OUT_RPM`, `OUT_TAR` | Write the package to this exact path |
| `PREBUILT_BIN` | Package this binary instead of building one |
| `CARGO_OFFLINE=1` | Do not use the network; crates must already be downloaded |
| `REQUIRE_RPM=1` | Make `build-all.sh` fail instead of skipping the RPMs |
| `SOURCE_DATE_EPOCH` | Timestamp for packaged files. Defaults to the last commit |

The version is the one in `Cargo.toml`. If the current commit is not tagged
`v<version>`, a snapshot suffix is added so later builds sort as upgrades:
`0.1.0+git20261222.abcdef12` for the Debian package and the archive, and release
`1.git20261222.abcdef12` for the RPM. Packages are reproducible: file times come from
`SOURCE_DATE_EPOCH` and owners are root.

| Installed path | Content |
|----------------|---------|
| `/usr/bin/monknux` | Static binary |
| `/usr/share/man/man1/monknux.1.gz` | Manual page |
| `/usr/share/doc/monknux-file-explorer/` | Changelog; on Debian also license and third-party licenses |
| `/usr/share/licenses/monknux-file-explorer/` | RPM only: license and third-party licenses |

The packages have no dependencies, configuration files, services or maintainer scripts.
They suggest `poppler-utils`, which supplies `pdftotext`. Translations are compiled into
the binary, so there are no locale files to install.

Test a package on a clean Debian 13, as CI does for both architectures:

```sh
docker run --rm --network none -v "$PWD:/src:ro" debian:trixie-slim \
    /src/packaging/test-deb.sh /src/dist/monknux-file-explorer_<version>_amd64.deb
```

## Publish in the Monknux APT repository

`monknux-file-explorer` is an optional package of Monknux OS: it is offered by
`https://apt.monknux.monkey.eng.br` and no image installs it. After publishing the GitHub
release, run the workflow **Publish an Optional Package to the APT Repository**
(`apt-publish-package.yml`) in
[monknux-distro](https://github.com/monkeyweb-orion/monknux-distro) with the version,
first with `dry_run` on, then off. It takes the `.deb` files from the release, checks them
and signs the new index, without rebuilding or publishing any other package.

A published version is immutable. To change anything, release a new version.

## Preinstall in Monknux OS images

This is not needed for the APT repository. Use it only to ship the program inside the images.

[`packaging/monknux-os/integration.patch`](../packaging/monknux-os/integration.patch) adds
the package to [monknux-distro](https://github.com/monkeyweb-orion/monknux-distro). It
follows the existing `fwbull` pattern: clone a pinned commit, build the package into
`.cache/debs/<arch>/`, and let `build-debs.sh` add it to the local repository.

| File in monknux-distro | Change |
|------------------------|--------|
| `build/build-file-explorer.sh` | New. Clones the pinned commit and builds the package |
| `build/build-debs.sh` | Copies the package into `out/debs/<arch>/` before indexing |
| `build/build-rootfs.sh` | Installs the package in every image |
| `Makefile` | Adds `make file-explorer` and `make file-explorer-arm64` |
| `THIRD-PARTY-LICENSES.md` | Records the component |

This repository must be published first, since the build clones it.

1. In `monknux-distro`, on a clean branch, apply the patch:

   ```sh
   git apply ../monknux-file-explorer/packaging/monknux-os/integration.patch
   ```

2. In `build/build-file-explorer.sh`, set `FILE_EXPLORER_REF` to the full commit hash
   to ship. The script stops while it is empty, so an unpinned build cannot happen by
   accident.
3. Build and check:

   ```sh
   make file-explorer
   make rust-bins debs
   make vps-base test-vps-base
   ```

   For ARM64, run `make file-explorer-arm64` and add `ARCH=arm64` to the other commands.
4. Add the new step wherever CI builds `fwbull` (`.github/workflows/`), and record the
   package in the distribution's changelog.

To ship it only in some images, remove it from the initial `MONKNUX_DEBS` list in
`build/build-rootfs.sh` and add it to the relevant `case` branches.

To update the shipped version later, change `FILE_EXPLORER_REF` and delete
`.cache/monknux-file-explorer`.

## Release checklist

1. Update `version` in `Cargo.toml`, the version and date in `man/monknux.1`, the
   status line in the four READMEs, and `CHANGELOG.md`: rename `[Unreleased]` to
   `[<version>] - <date>`.
2. If dependencies changed, run `packaging/third-party-licenses.sh`.
3. Run the checks in [CONTRIBUTING.md](../CONTRIBUTING.md#checks).
4. Commit, tag `v<version>` and push the tag. The release workflow runs the tests,
   builds every artifact for both architectures and opens a **draft** GitHub release
   whose notes are that version's section of `CHANGELOG.md`. Review and publish it.
5. Publish it in the APT repository, as described above. If the images preinstall it, also
   update `FILE_EXPLORER_REF` in `monknux-distro`.
