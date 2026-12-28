# monknux-file-explorer

A fast file explorer with document preview for the Linux terminal, written in Rust.
It ships as one static binary, `monknux`, and works on a bare TTY, in terminal
emulators and over SSH. The interface speaks English, Portuguese, Spanish and French.

[Português](README.pt-BR.md) · [Español](README.es.md) · [Français](README.fr.md) ·
[User guide](docs/USAGE.md) · [Architecture](docs/ARCHITECTURE.md) · [Packaging](docs/PACKAGING.md) ·
[Contributing](CONTRIBUTING.md)

```text
 / > home > ana > project > docs
┌ Tree ──────────────────────┐┌ docs [icons] 2 items ──────────────┐
│▼ project/                  ││    ┌──┐            ┌─────┐         │
││ ► assets/                 ││    │  └──┐         │ PDF │         │
││ ▼ docs/                   ││    └─────┘         └─────┘         │
││ │ ► notes/                ││     notes/        report.pdf       │
││ │   report.pdf            ││                                    │
││   README.md               ││                                    │
└────────────────────────────┘└────────────────────────────────────┘
```

> **Status: alpha (0.1.1).** Feedback and bug reports are very welcome.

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
- **Set permissions** with ready-made choices or a simple grid, for one item or a whole
  folder, with suggestions and warnings about risky settings.
- **Inspect** properties: owner, permissions, dates, line and word counts, PDF
  metadata and folder totals.
- **Speak your language:** English, Portuguese (Brazil), Spanish and French, chosen from
  your locale.

Moving the selection never opens a file. You open one with `Enter`, `→` or `Space`.

## Install

Download a package for your system from the
[releases page](https://github.com/monkeyweb-orion/monknux-file-explorer/releases).
Every release has builds for x86_64 (`amd64`) and 64-bit ARM (`arm64`/`aarch64`), and
`SHA256SUMS` to check them.

| System | File | Install |
|--------|------|---------|
| Debian, Ubuntu, Monknux OS and derivatives | `monknux-file-explorer_<version>_amd64.deb` | `sudo apt install ./monknux-file-explorer_*_amd64.deb` |
| Fedora, RHEL, openSUSE and derivatives | `monknux-file-explorer-<version>-1.x86_64.rpm` | `sudo dnf install ./monknux-file-explorer-*.x86_64.rpm` |
| Any Linux distribution | `monknux-<version>-linux-x86_64.tar.gz` | Unpack, then follow `INSTALL.txt` |

The binaries are fully static: they need no libraries and run on any distribution.
`pdftotext` (package `poppler-utils`) is optional. When present it is used for PDF
text; otherwise a built-in extractor takes over.

### From source

You need Git and Rust 1.89 or newer. No C compiler is required.

```sh
git clone https://github.com/monkeyweb-orion/monknux-file-explorer
cd monknux-file-explorer
cargo install --path .
```

To build the static binary and packages yourself, see [Packaging](docs/PACKAGING.md).

## Quick start

```sh
monknux              # current folder
monknux /etc         # another folder
monknux notes.md     # open a file directly
monknux --lang fr    # choose the interface language
```

| Key | Action |
|-----|--------|
| Arrows, `Enter` | Move, open |
| `Tab` | Switch between sidebar and main panel |
| `t` / `v` | Sidebar as tree or list / panel as icons or list |
| `f` / `F` | Search file names / inside files |
| `n` / `N` | New document / new folder |
| `F2`, `F6`, `Del` | Rename, move, remove |
| `P` | Permissions |
| `C` / `X` | Compress / extract |
| `G`, then `F` | While reading: go to the end / follow new lines |
| `Ctrl+C`, `Ctrl+X`, `Ctrl+V` | Copy, cut, paste |
| `i` | Properties |
| `?` / `q` | All keys / quit |

The [user guide](docs/USAGE.md) covers every key and behaviour.

## Language

The interface follows your locale, like other command-line programs: `LANGUAGE`,
`LC_ALL`, `LC_MESSAGES`, then `LANG`. Other languages fall back to English. To choose
one for monknux only, use `--lang` or the `MONKNUX_LANG` variable:

```sh
monknux --lang pt-BR
export MONKNUX_LANG=es   # en, pt-BR, es or fr
```

Translations live in [`po/`](po/) as standard gettext files. Corrections and new
languages are welcome: see [Contributing](CONTRIBUTING.md#translations).

## Known limits

- Scanned PDFs have no text to show: there is no OCR.
- Office previews show the main text only: no images, headers, footers, footnotes or
  comments. Old `.doc` and `.ppt` files are not supported; `.xls` is.
- Rendered Markdown, re-indented JSON and UTF-16 text stop at the first 4 MB. Other
  text can be read to the end at any size.
- Archives protected by a password, 7z and rar cannot be opened.
- Actions apply to one item at a time.
- Permissions can be changed, but not the owner, group or ACLs.
- Items on another filesystem cannot go to the trash, only be deleted permanently.

## License

[MIT](LICENSE). The binary also contains third-party code and syntax definitions
under their own licenses, listed in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
Please follow the [Code of Conduct](CODE_OF_CONDUCT.md) when taking part in the project.
