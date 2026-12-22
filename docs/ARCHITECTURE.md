# Architecture

`monknux` is a single-process terminal application. The main thread owns all state
and draws the screen. Anything that can be slow runs elsewhere and sends messages back.

## Principles

1. **The interface never waits for a document.** Previews, searches, properties and
   copies run off the main thread and can be cancelled. Listing a folder is the
   exception: it is done on the main thread.
2. **Opening is explicit.** Moving the selection reads metadata, never content.
3. **No data loss.** No operation overwrites the content of an existing item.
4. **File content is untrusted.** Control characters are stripped before drawing, and
   PDFs, spreadsheets and office documents are parsed in a separate process.
5. **One binary for any distribution.** Static musl builds, pure-Rust dependencies and
   the terminal's own 16 colours.

## Modules

| Path | Responsibility |
|------|----------------|
| `src/main.rs` | Arguments, terminal setup and restore, event loop, launching the editor |
| `src/app.rs` | Application state, navigation, reading, keyboard dispatch |
| `src/app/actions.rs` | Prompts, clipboard and file actions |
| `src/ui.rs` | All drawing; help text |
| `src/tree.rs` | Sidebar tree, kept as a flat list of visible nodes |
| `src/files.rs` | Folder listing, sorting, metadata formatting |
| `src/doc.rs` | Document lines and styles, wrapping, in-document find, sanitising |
| `src/preview/` | Preview worker: detection, decoding, highlighting, Markdown, JSON, PDF |
| `src/preview/source.rs` | Random access to large and compressed text |
| `src/preview/office.rs`, `sheet.rs` | Office documents and spreadsheets |
| `src/preview/log.rs` | Log detection and colours |
| `src/archive.rs` | Decompression, archive listing, compress and extract |
| `src/search.rs` | Recursive name and content search |
| `src/ops.rs` | Copy, move, trash, delete, path completion |
| `src/perms.rs` | Permission choices, suggestions and recursive apply |
| `src/props.rs` | Properties window |
| `src/prefs.rs` | Remembered display choices |
| `src/i18n.rs` | Language detection, message catalogs, plural forms, date and number formats |
| `po/` | Translations in gettext format, embedded in the binary |

## Event loop

`run` in `main.rs` polls for keys, handles every pending key, and redraws only when
something changed. The poll timeout is 5 ms while a preview is arriving, 30 ms during a
search or copy, 250 ms while following a file, and 1 s when idle. Each idle tick compares
size and modification time of the open document and the visible folders, and reloads what
changed. A change of permissions alone is not noticed.

## Previews

One long-lived worker receives requests carrying an increasing id. A newer id cancels
the older request. The worker answers in stages: `Start` with plain text, `Style` with
colours in batches, `Append` for PDF pages, then `Done`. This is why text appears before
its colours. Recent documents stay in a small in-memory cache, validated by size and
modification time.

**Large text.** Above 4 MB a document holds a 2 MB window, cut at line breaks, plus the
file offset of each line. The request says which part is wanted: start, end, an offset, a
line or the next match. When reading nears an edge, the window is requested again around
the current position, and the first visible line is restored through its offset. Lines
before the window are counted afterwards, from the nearest point already known.
Compressed text is unpacked on demand into an unnamed temporary file, which then works
like any other file.

**Office.** docx, pptx, odt, odp and epub are zip files with XML. The XML is turned into
the event types of the Markdown parser and drawn by the same renderer. This happens in
`monknux` running itself with `--extract-office-child`, or `--extract-sheet-child` for
spreadsheets, as for PDFs below. The renderer also limits nesting, table columns and total
memory, since Markdown is drawn in the main process.

**PDF.** `pdftotext` is tried first. If it is missing or yields nothing, `monknux`
runs itself with the internal option `--extract-pdf-child` (`--pdf-info-child` for the
properties window), which limits its memory and
discards anything the PDF library prints. A malformed file can crash that process
without affecting the interface.

## Search

Two to eight threads share a stack of tasks (a folder or a batch of files). Files are
read in blocks that end at a line break, so file size is not limited. ASCII terms are
matched by scanning for their rarest byte; other terms are matched after decoding, with
an ASCII fragment used to discard blocks early. Dropping the `Finder` cancels its threads.

## File operations

One operation runs at a time, in its own thread.

- Renames use `renameat2(RENAME_NOREPLACE)`. On kernels or filesystems without it, the
  code checks first and then renames, which leaves a small race.
- Copies create every file and folder exclusively. After a failure or cancellation,
  only what that copy created is removed.
- Moves between filesystems copy everything before deleting the source.
- Extraction rejects unsafe paths, creates every file exclusively, then hard links, then
  folder permissions and symbolic links. No entry can be written through a link that came
  from the archive.
- Permission changes never follow symbolic links. Inside a folder, each item is opened
  relative to its parent's descriptor and changed through its own, so swapping a name for a
  link midway has no effect. This goes through `/proc/self/fd`, so it needs `/proc`. A folder
  is changed after its contents, since it may become inaccessible. Failures inside it are
  counted, not fatal.
- The trash follows the freedesktop.org layout, home trash only.

## Translations

Interface text is written in English in the source, inside `tr!("...")`, `trn!(n, "one",
"many")` or, in `const` tables, `n_!("...")` with `i18n::tr` at display time. `{}`
placeholders take arguments in order and `{0}`, `{1}` let a translation reorder them.
The catalogs in `po/*.po` are included with `include_str!` and parsed on first use, so
the binary stays self-contained and needs no locale files at run time.

The language is decided once: `--lang` sets `MONKNUX_LANG` at start-up, before any
thread exists, so the helper processes that read documents inherit it. Otherwise the
usual locale variables are read in gettext order.

`i18n::tests::every_message_is_translated` scans the source for marked text and fails
if any catalog misses a message, has a stale one, or changes the placeholders. It also
checks that `po/monknux.pot` is current. Unit tests run in Portuguese, so the UI
assertions also check that catalog; `ui::tests::every_language` draws the main screens in
every language.

## Tests

`cargo test` runs unit tests beside each module. UI tests draw to an in-memory terminal
at sizes from 1×1 to 200×60. File tests work in unique folders under the system
temporary directory and never touch the real trash.
