# monknux-file-explorer

A fast file explorer with document preview for the Linux terminal, written in Rust.
It ships as one static binary, `monknux`, and works on a bare TTY, in terminal
emulators and over SSH.

[Português](README.pt-BR.md) · [User guide](docs/USAGE.md) · [Architecture](docs/ARCHITECTURE.md) · [Packaging](docs/PACKAGING.md) · [Contributing](CONTRIBUTING.md)

```text
 / > home > ana > project > docs
┌ Árvore ────────────────────┐┌ docs [ícones] 2 itens ─────────────┐
│▼ project/                  ││    ┌──┐            ┌─────┐         │
││ ► assets/                 ││    │  └──┐         │ PDF │         │
││ ▼ docs/                   ││    └─────┘         └─────┘         │
││ │ ► notes/                ││     notes/        report.pdf       │
││ │   report.pdf            ││                                    │
││   README.md               ││                                    │
└────────────────────────────┘└────────────────────────────────────┘
```

> **Status: alpha (0.1.0).** The interface is currently available in Brazilian
> Portuguese only. Translations are welcome: see [Contributing](CONTRIBUTING.md#translations).

## Features

- **Browse** with a folder tree or flat list, a breadcrumb, and icon or list view.
- **Preview** source code with syntax highlighting, rendered Markdown, JSON, YAML,
  TOML, plain text and a hex dump of binaries.
- **Read documents** without an office suite: PDF, Word, Excel, PowerPoint,
  OpenDocument and EPUB, as text with headings, lists and tables.
- **Read logs** of any size: jump to the end at once, follow new lines like `tail -f`,
  and open rotated `.gz` files directly.
- **Compress and extract** zip and tar archives, and list their contents.
- **Search** recursively by file name or inside files, including documents and
  compressed text.
- **Manage** files: create, rename, move, copy, cut, paste and remove. Existing
  items are never overwritten, and removal goes to the trash by default.
- **Inspect** properties: owner, permissions, dates, line and word counts, PDF
  metadata and folder totals.

Moving the selection never opens a file. You open one with `Enter`, `→` or `Space`.

## Install

### Monknux OS, Debian, Ubuntu and derivatives

Build the package for your architecture (`amd64` or `arm64`) and install it:

```sh
packaging/build-deb.sh amd64
sudo apt install ./dist/monknux-file-explorer_*_amd64.deb
```

### Any other distribution

You need Rust 1.89 or newer. No C compiler is required.

```sh
rustup target add x86_64-unknown-linux-musl
cargo static
install -Dm755 target/x86_64-unknown-linux-musl/release/monknux ~/.local/bin/monknux
```

For 64-bit ARM, add the `aarch64-unknown-linux-musl` target and run `cargo static-arm64`.

`pdftotext` (package `poppler-utils`) is optional. When present it is used for PDF
text; otherwise a built-in extractor takes over.

## Quick start

```sh
monknux              # current folder
monknux /etc         # another folder
monknux notes.md     # open a file directly
```

| Key | Action |
|-----|--------|
| Arrows, `Enter` | Move, open |
| `Tab` | Switch between sidebar and main panel |
| `t` / `v` | Sidebar as tree or list / panel as icons or list |
| `f` / `F` | Search file names / inside files |
| `n` / `N` | New document / new folder |
| `F2`, `F6`, `Del` | Rename, move, remove |
| `C` / `X` | Compress / extract |
| `G`, then `F` | While reading: go to the end / follow new lines |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copy, cut, paste |
| `i` | Properties |
| `?` / `q` | All keys / quit |

The [user guide](docs/USAGE.md) covers every key and behaviour.

## Known limits

- Scanned PDFs have no text to show: there is no OCR.
- Office previews show the main text only: no images, headers, footers, footnotes or
  comments. Old `.doc` and `.ppt` files are not supported; `.xls` is.
- Rendered Markdown, re-indented JSON and UTF-16 text stop at the first 4 MB. Other
  text can be read to the end at any size.
- Archives protected by a password, 7z and rar cannot be opened.
- Actions apply to one item at a time.
- Items on another filesystem cannot go to the trash, only be deleted permanently.

## License

[MIT](LICENSE). The binary also contains third-party code and syntax definitions
under their own licenses, listed in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
