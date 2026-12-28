# Security policy

## Supported versions

Fixes go to the `main` branch and the next release. Only the latest release is supported.

## Report a vulnerability

Please do not open a public issue. Use one of these private channels:

1. **GitHub Security Advisories** (preferred): *Report a vulnerability* in the
   **Security** tab of `monkeyweb-orion/monknux-file-explorer`.
2. **Email:** `fernando@monkey.eng.br`, with `[SECURITY] monknux-file-explorer` in the subject.

Include the version, steps to reproduce and, if possible, a sample file. We aim to
reply within 72 hours.

## What to expect from the program

- It runs with your permissions and makes no network connections.
- Control characters, text direction overrides and escape sequences in files and file
  names are removed before display, so they cannot control the terminal.
- PDFs, spreadsheets and office documents are read in a separate process. The built-in
  extractors have a 2 GB memory limit.
  This contains crashes; it is **not** a sandbox, and that process still has your
  permissions.
- Extraction writes only inside the new destination folder. Items with absolute paths or
  `..` are skipped, symbolic links are created last so nothing is written through them,
  and setuid bits and device files are dropped. A symbolic link may still *point* outside
  the folder. Permissions respect your umask. Extraction stops and cleans up before using
  the last 5% of the disk (at most 1 GB); `Esc` also cancels and cleans up.
- Copies lose the setuid and setgid bits, as with `cp`. A move to another filesystem keeps
  them only if the owner could be kept.
- Permissions change only after an explicit confirmation. Symbolic links are never followed.
  Applying to a whole folder stays on one filesystem, is refused on system folders and never
  opens up items that look like keys or passwords, which are recognised by name only. Setuid,
  setgid and sticky bits are kept.
- Compressed text over a few megabytes is unpacked to an unnamed temporary file, up to
  4 GB or half the free space. It disappears when the document is closed.
- `pdftotext` and your editor are looked up in `PATH` and run directly, not through a shell.
- Running it as root gives file actions root's reach. Prefer a normal user.
