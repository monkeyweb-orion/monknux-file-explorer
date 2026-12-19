# Packaging

The Debian package is `monknux-file-explorer`. It installs the command `monknux`.

## Build the package

Requirements: Rust 1.89 or newer, the musl target for the architecture, and `dpkg-deb`.

```sh
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
packaging/build-deb.sh amd64
packaging/build-deb.sh arm64
```

Either architecture builds on an x86_64 or ARM64 host, because the bundled `rust-lld` does
the linking. Results go to `dist/`.

| Variable | Effect |
|----------|--------|
| `OUT_DEB` | Write the package to this exact path |
| `CARGO_OFFLINE=1` | Do not use the network; crates must already be downloaded |
| `SOURCE_DATE_EPOCH` | Timestamp for packaged files. Defaults to the last commit |

The version is the one in `Cargo.toml`. If the current commit is not tagged
`v<version>`, `+git<date>.<commit>` is appended, so later builds sort as upgrades.

| Installed path | Content |
|----------------|---------|
| `/usr/bin/monknux` | Static binary |
| `/usr/share/man/man1/monknux.1.gz` | Manual page |
| `/usr/share/doc/monknux-file-explorer/` | License, third-party licenses, changelog |

The package has no dependencies, configuration files, services or maintainer scripts.
It suggests `poppler-utils`, which supplies `pdftotext`.

## Integrate with Monknux OS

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
   status line in both READMEs, and `CHANGELOG.md`.
2. If dependencies changed, run `packaging/third-party-licenses.sh`.
3. Run the checks in [CONTRIBUTING.md](../CONTRIBUTING.md#checks).
4. Commit, tag `v<version>` and push the tag. The release workflow builds both
   packages and opens a **draft** GitHub release for review.
5. Update `FILE_EXPLORER_REF` in `monknux-distro`.
