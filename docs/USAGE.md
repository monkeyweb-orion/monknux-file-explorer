# User guide

Start with `monknux [FOLDER or FILE]`. Without an argument it opens the current
folder. The interface is in English, Portuguese (Brazil), Spanish or French (see
[Language](#language)); this guide quotes the English on-screen labels. Press `?` at any
time while browsing or reading to see all keys.

[Screen](#screen) · [Navigate](#navigate) · [Display](#display) ·
[Read a document](#read-a-document) · [Search](#search) · [Manage files](#manage-files) ·
[Permissions](#permissions) · [Language](#language) · [Quit](#quit)

## Screen

- **Top line:** the current location as a breadcrumb.
- **Sidebar:** a folder tree (`Tree`) or the flat list of the current folder (`Files`).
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
| `PgUp` / `PgDn`, `Ctrl+U` / `Ctrl+D` | One page / half a page up or down |
| `g` / `G`, `Home` / `End` | First / last item |
| `/` | Filter the list, or jump to a name in the tree |
| `L` or `Ctrl+L` | Type a path. `Tab` completes folder names, `~` is your home |
| `~` | Go to your home folder |
| `r` | Reload |

In the tree, `Enter` on the folder that is already current collapses it. Left at the
root moves the root one level up. In icon view the arrows move in the grid, so use
`Backspace` to go to the parent folder.

The open document refreshes by itself when another program changes it, and so do visible
folders when items are added, removed or renamed. Press `r` to update sizes, dates and
permissions changed by other programs.

## Display

| Key | Action |
|-----|--------|
| `t` | Sidebar: tree or list |
| `v` | Main panel: icons or list |
| `.` | Show or hide hidden files |
| `s` | Sort by name, size or date |
| `i` | Properties. For a symbolic link, those of the original item |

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
at the folder under the cursor. You can rename, move, copy, remove
or change the permissions of results directly.

- **Names** ignore case and accents. Several words must all appear, in any order.
  With `*` or `?`, the pattern must match the whole name, as in `*.pdf`.
- **Content** ignores case but not accents. Lines are reported once each. Binary
  files are skipped. PDFs and office documents are searched through their text, and
  gz, bz2, xz and zst files through the text inside. Archives (zip, tar) are not searched.
- Hidden items are included only while they are visible (`.`).
- Symbolic links are not followed. `/proc`, `/sys`, `/dev` and `/run` are skipped
  when you search from above them.
- UTF-16 files are searched up to their first 64 MB.
- The search stops at 10,000 results and marks the count with `+`.

## Manage files

| Key | Action |
|-----|--------|
| `n` | New empty document |
| `N` or `F7` | New folder |
| `F2` or `R` | Rename |
| `F6` or `m` | Move: type a folder or a new path |
| `Del` | Remove, after confirmation |
| `P` | [Permissions](#permissions) |
| `C` | Compress |
| `X` | Extract |
| `Ctrl+C` or `c` | Copy |
| `Ctrl+X` or `x` | Cut |
| `Ctrl+V` or `p` | Paste |
| `e` | Edit the selected file in `$VISUAL` or `$EDITOR` |

Actions apply to the selected item, one at a time. While you are reading a document, only
`Ctrl+C`, `Ctrl+X`, `Ctrl+V`, `X` and `e` work; go back to the list for the others.

In the tree, new and pasted items go into the folder under the cursor. Elsewhere they
go into the current folder. The prompt names the destination of new items.

**Nothing is overwritten.** A pasted copy whose name is taken becomes `name (copy)`, in the interface language.
A move onto an existing name is refused.

**Removing** asks first. `Enter` or `y` (also `s` or `o`, for *sí*, *sim* and *oui*) sends the item to the desktop trash
(`~/.local/share/Trash`), where graphical file managers can restore it. `D` deletes it
permanently. Items on another filesystem can only be deleted permanently.

**Compressing** creates the archive beside the original. The name you type sets the
format: `.zip` (suggested), `.tar.gz`, `.tgz`, `.tar`, or `.gz` for a single file.

**Extracting** always creates a new folder, named after the archive unless you change it.
A single file such as `log.gz` becomes a file. Supported: zip, tar, tar.gz, tar.bz2,
tar.xz, tar.zst, gz, bz2, xz and zst. Password-protected archives are refused. Items that
would land outside the folder are skipped and counted in the final message. If the content
would fill the disk, extraction stops and removes what it wrote.

**Long operations** run in the background with a percentage. `Esc` cancels, and the
partial result is cleaned up. A move between filesystems removes the original only after
the whole copy succeeds. Permissions, modification times and symbolic links are kept,
except that copies lose the setuid and setgid bits;
extended attributes, ACLs and hard-link relations are not.

## Permissions

`P` opens a window showing who can read, change and execute the selected item. Nothing
changes until you press `[ Apply ]`. `[ Cancel ]` or `Esc` closes the window
without changes.

The quickest way is a preset. For example, `P`, `1`, `Enter`, `Enter` makes an item private:
the first `Enter` goes to the apply button and the second presses it.

| Key | Action |
|-----|--------|
| `1` | Only the owner reads and changes |
| `2` | The owner changes, everyone reads |
| `3` | Owner and group change, no access for others |
| `4` | Read-only: nobody changes |
| `x` | Files: executable or not |
| `c` | Folders: include everything inside, or not |
| `s` | Accept the suggestion, when there is one |
| Arrows, then `Space` | Move in the grid, then tick or untick |
| `Tab` | Go to the cancel button, then to apply |
| `Enter` | In the grid, go to the apply button. On a button, press it |

Presets keep programs executable and folders accessible. The window suggests making keys and
passwords private, and scripts and AppImages executable. It warns when any user could change
the item, or when the owner would lose access.

**Whole folders.** With `c`, subfolders get the same permissions as the folder. Files get the
same read and change rights, but only those already executable can be executed.

- This cannot be undone. Cancelling keeps what was already changed.
- Items that look like keys or passwords (`.ssh`, `.gnupg`, `.env`, `*.key`, `*.pem` and
  similar) never become more open than they were.
- Items you may not change, items on other disks and special files are left alone and
  counted in the final message. Symbolic links are skipped.
- `c` is refused on system folders such as `/`, `/etc` and `/usr`.

**Limits.** Only the owner or root can change permissions. A symbolic link has none of its
own, so select the original item. Changing the owner or group is not supported. ACLs are not
shown. Setuid, setgid and sticky bits are kept but not shown.

## Language

The interface follows the usual locale variables, in the same order as gettext:
`LANGUAGE` (a colon-separated list of preferences, used only when a locale is set),
`LC_ALL`, `LC_MESSAGES`, then `LANG`. The first supported language wins; anything else
gives English. Any Portuguese locale gives Brazilian Portuguese.

| To choose | Use |
|-----------|-----|
| For one run | `monknux --lang es` |
| For monknux only, always | `export MONKNUX_LANG=fr` in your shell profile |

Accepted codes are `en`, `pt-BR`, `es` and `fr`; forms such as `pt_BR.UTF-8` work too.
Dates in the list and properties follow the language: `2026-12-22` in English and
`22/12/2026` in the others. Key names such as `Enter`, `Esc` and `Tab` stay the same.

## Quit

`q` or `Ctrl+Q`. While a file operation is running you must wait for it or cancel it.
`Ctrl+C` copies; it does not quit.
