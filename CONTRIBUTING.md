# Contributing

Bug reports, ideas, translations and pull requests are welcome, in English, Portuguese,
Spanish or French. Please follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Set up

You need Rust 1.89 or newer with `rustfmt` and `clippy`. Then run `cargo run`.
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) explains how the code is organised.

## Checks

Run these before opening a pull request. CI runs them too.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

If you change a script in `packaging/`, also run `shellcheck -x packaging/*.sh`.

## Guidelines

- Keep each pull request to one topic, and add a test for behaviour you change.
- Do not block the main thread on file content. See the principles in the architecture guide.
- Do not add a code path that overwrites user files.
- Sanitise any text that comes from files or file names before drawing it.
- Draw only characters that exist in the default Linux console font.
- Prefer dependencies without C code, so that the static builds stay simple. After
  changing dependencies, run `packaging/third-party-licenses.sh`.
- New keys belong in the `HELP` table in `src/ui.rs`, `docs/USAGE.md` and `man/monknux.1`.
  Update the READMEs together when a main feature or key changes.
- Interface text is written in English inside `tr!`, `trn!` or `n_!`, never as a bare
  string. See [Translations](#translations).

Code comments are in Brazilian Portuguese; documentation and interface source text are
in English.

## Translations

Translations are standard gettext catalogs in [`po/`](po/): `pt_BR.po`, `es.po` and
`fr.po`, with `monknux.pot` as the template. They are embedded in the binary at build
time. Edit them with any text editor, [Poedit](https://poedit.net/) or a translation
platform.

**Improve a translation.** Edit the `msgstr` lines in the language's `.po` file and run
`cargo test`. Keep the `{}` placeholders: their number must match the English text, and
`{0}`, `{1}` may be used to change their order. Keep text short where space is tight,
such as key hints, window titles and the permissions window, which is 60 columns wide.
`MONKNUX_LANG=fr cargo run` shows the result.

**Add or change interface text.** In the code:

```rust
self.message = Some(tr!("Renamed to {}", name));       // text with arguments
let label = trn!(n, "{} item", "{} items");             // singular and plural
const HINTS: &[&str] = &[n_!("open"), n_!("quit")];     // const tables; show with i18n::tr
```

Then refresh the template and merge it into the catalogs:

```sh
MONKNUX_UPDATE_POT=1 cargo test i18n
for f in po/*.po; do msgmerge --quiet --update --no-fuzzy-matching "$f" po/monknux.pot; done
```

Translate the new entries in every catalog. `cargo test` lists any message that is
missing, untranslated, stale or has different placeholders. If you cannot translate into
a language, say so in the pull request and a maintainer will help.

**Add a language.** Copy `po/monknux.pot` to `po/<code>.po`, fill in the header
(`Language`, `Plural-Forms`) and the translations. In `src/i18n.rs`, add the language to
`Lang`, `LANGS`, `CATALOGS`, `Lang::parse` and the plural rule in `Lang::singular`, and
to the expectations in `ui::tests::every_language`. Then list it in the READMEs, the
user guide and the manual page. Opening an issue first helps avoid duplicate work.

## Report a bug

Include the version (`monknux --version`), distribution, terminal and `$TERM`, what you
did and what happened. Attach a sample file if a preview is wrong, without private data.
Report security problems privately: see [SECURITY.md](SECURITY.md).

Contributions are licensed under the [MIT License](LICENSE).
