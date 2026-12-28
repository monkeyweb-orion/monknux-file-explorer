# Changelog

The format follows [Keep a Changelog](https://keepachangelog.com/), and the project uses
[Semantic Versioning](https://semver.org/).

## [0.1.1] - 2026-12-28

### Security

- Copying no longer keeps the setuid and setgid bits. A copy made by root of another
  user's setuid program became a setuid root program. Moving to another filesystem keeps
  the bits only when the owner is kept too.
- Extraction stops, and removes what it wrote, before the content fills the disk.

## [0.1.0] - 2026-12-22

First public version, planned as 0.1.0.

### Added

- Folder tree or list sidebar, breadcrumb, icon and list views.
- Preview of source code, Markdown, JSON, YAML, TOML, PDF, plain text and binaries.
- Text preview of docx, pptx, xlsx, xls, odt, odp, ods and epub.
- Large text files and logs readable to the end, with a follow mode, coloured dates and
  severities, and direct opening of gz, bz2, xz and zst.
- Compress to zip, tar, tar.gz and gz. List and extract zip, tar (plain or compressed)
  and single compressed files.
- Files open only on an explicit action.
- Properties window.
- Create, rename, move, copy, cut, paste and remove, with trash support.
- Permissions window with presets, suggestions and warnings, for one item or a whole folder.
- Recursive search by name and by content, including documents and compressed text.
- Interface in English, Brazilian Portuguese, Spanish and French, chosen from the locale,
  `MONKNUX_LANG` or `--lang`. Dates and thousands separators follow the language.
- Static binaries, Debian and RPM packages, and tar.gz archives for x86_64 and ARM64.
