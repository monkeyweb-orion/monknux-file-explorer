# User guide

Start with `monknux [FOLDER or FILE]`. Without an argument it opens the current
folder. The interface is in Brazilian Portuguese; this guide quotes on-screen
labels where they help.

## Screen

- **Top line:** the current location as a breadcrumb.
- **Sidebar:** a folder tree (`Árvore`) or the flat list of the current folder (`Arquivos`).
- **Main panel:** the current folder, the open document, or search results.
- **Bottom lines:** details of the selected item, then the main keys.

On terminals narrower than 70 columns, one panel is shown at a time. `Tab` switches.

## Navigate

| Key | Action |
|-----|--------|
| Arrows or `h` `j` `k` `l` | Move. Right opens, left goes back or collapses a branch |
| `Enter` | Open a folder or file |
| `Space` | Open a file without leaving the sidebar. If it is already open, page down |
| `Tab` | Switch between sidebar and main panel |
| `Esc` | Go back, or close the document, filter or search results |
| `g` / `G` | First / last item |
| `/` | Filter the list, or jump to a name in the tree |
| `L` or `Ctrl+L` | Type a path. `Tab` completes folder names, `~` is your home |
| `~` | Go to your home folder |
| `r` | Reload |

In the tree, `Enter` on the folder that is already current collapses it. Left at the
root moves the root one level up. In icon view the arrows move in the grid, so use
`Backspace` to go to the parent folder.

Folders and the open document refresh by themselves when other programs change them.

## Display

| Key | Action |
|-----|--------|
| `t` | Sidebar: tree or list |
| `v` | Main panel: icons or list |
| `.` | Show or hide hidden files |
| `s` | Sort by name, size or date |
| `i` | Properties |

`t` and `v` are remembered in `$XDG_CONFIG_HOME/monknux/config` (normally
`~/.config/monknux/config`).

## Read a document

| Key | Action |
|-----|--------|
| Up, Down, `PgUp`, `PgDn`, `Space`, `b` | Scroll |
| `J` / `K` | Scroll three lines, even from the sidebar |
| `/`, then `n` / `N` | Find in the document, next and previous match |
| `w` | Line wrapping on or off. When off, left and right scroll sideways |
| `m` | Rendered view or source (Markdown, minified JSON) |
| `F` | Follow the end of the file as it grows. `F` again or scrolling up stops |
| `X` | Extract the open archive |
| `e` | Edit in `$VISUAL` or `$EDITOR`, or else `nano`, `vim` or `vi` |

| Type | Preview |
|------|---------|
| Source code | Syntax highlighting, detected by name, extension or first line |
| Markdown | Rendered, with tables fitted to the panel |
| JSON, YAML, TOML | Highlighted. JSON with very long lines is re-indented |
| PDF | Text, page by page |
| Word, PowerPoint, odt, odp, epub | Text with headings, lists and tables |
| xlsx, xls, ods | Aligned grid, up to 5,000 rows and 100 columns per sheet. Left and right scroll |
| Logs | Dates and severities (`ERROR`, `WARN`, `INFO`...) in colour |
| gz, bz2, xz, zst | The text inside, as if it were not compressed |
| zip, tar, tar.gz and similar | List of contents: size, date and path |
| Text | UTF-8, UTF-16 and Windows-1252/Latin-1 |
| Binary | Hex dump of the first 4 KB |

**Large files.** Text over 4 MB is loaded a piece at a time as you scroll, so size does
not matter: `G` goes straight to the end and `/` searches the whole file. Line numbers
appear once the lines above have been counted. Compressed files are unpacked only as far
as you read, so `G` takes longer on them. Rendered Markdown, re-indented JSON and UTF-16
text are the exception: they stop at the first 4 MB. For Markdown and JSON, `m` switches
to the source, which has no limit.

**Office documents** show the main text only, without images, headers, footers, footnotes
or comments. Old `.doc` and `.ppt` files must be converted first.

## Search

| Key | Action |
|-----|--------|
| `f` or `Ctrl+F` | Files and folders by name |
| `F` or `Ctrl+G` | Text inside files |
| `Enter` | Open the result. Content matches open at the matching line |
| `o` | Show the result in its folder |
| `/` | New search of the same kind |
| `Esc` | Stop and close the search |

Searches cover the current folder and everything below it. From the tree, they start
at the folder under the cursor. You can rename, move, copy or remove results directly.

- **Names** ignore case and accents. Several words must all appear, in any order.
  With `*` or `?`, the pattern must match the whole name, as in `*.pdf`.
- **Content** ignores case but not accents. Lines are reported once each. Binary
  files are skipped. PDFs and office documents are searched through their text, and
  gz, bz2, xz and zst files through the text inside. Archives (zip, tar) are not searched.
- Hidden items are included only while they are visible (`.`).
- Symbolic links are not followed. `/proc`, `/sys`, `/dev` and `/run` are skipped
  when you search from above them.
- The search stops at 10,000 results and marks the count with `+`.

## Manage files

| Key | Action |
|-----|--------|
| `n` | New empty document |
| `N` or `F7` | New folder |
| `F2` or `R` | Rename |
| `F6` or `m` | Move: type a folder or a new path |
| `Del` | Remove, after confirmation |
| `C` | Compress |
| `X` | Extract |
| `Ctrl+C` or `c` | Copy |
| `Ctrl+X` or `x` | Cut |
| `Ctrl+V` or `p` | Paste |

In the tree, new and pasted items go into the folder under the cursor. Elsewhere they
go into the current folder. The prompt names the destination of new items.

**Nothing is overwritten.** A pasted copy whose name is taken becomes `name (cópia)`.
A move onto an existing name is refused.

**Removing** asks first. `Enter` or `s` sends the item to the desktop trash
(`~/.local/share/Trash`), where graphical file managers can restore it. `D` deletes it
permanently. Items on another filesystem can only be deleted permanently.

**Compressing** creates the archive beside the original. The name you type sets the
format: `.zip` (suggested), `.tar.gz`, `.tgz`, `.tar`, or `.gz` for a single file.

**Extracting** always creates a new folder, named after the archive unless you change it.
A single file such as `log.gz` becomes a file. Supported: zip, tar, tar.gz, tar.bz2,
tar.xz, tar.zst, gz, bz2, xz and zst. Password-protected archives are refused. Items that
would land outside the folder are skipped and counted in the final message.

**Long operations** run in the background with a percentage. `Esc` cancels, and the
partial result is cleaned up. A move between filesystems removes the original only after
the whole copy succeeds. Permissions, modification times and symbolic links are kept;
extended attributes, ACLs and hard-link relations are not.

## Quit

`q` or `Ctrl+Q`. While a file operation is running you must wait for it or cancel it.
`Ctrl+C` copies; it does not quit.
