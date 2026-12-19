# Contributing

Bug reports, ideas and pull requests are welcome, in English or Portuguese.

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

## Guidelines

- Keep each pull request to one topic, and add a test for behaviour you change.
- Do not block the main thread on file content. See the principles in the architecture guide.
- Do not add a code path that overwrites user files.
- Sanitise any text that comes from files or file names before drawing it.
- Draw only characters that exist in the default Linux console font.
- Prefer dependencies without C code, so that the static builds stay simple. After
  changing dependencies, run `packaging/third-party-licenses.sh`.
- New keys belong in the `HELP` table in `src/ui.rs`, `docs/USAGE.md` and `man/monknux.1`.

Code comments and interface text are in Brazilian Portuguese; documentation is in English.

## Translations

Interface text is written directly in the source, mainly `src/ui.rs`, `src/app.rs`,
`src/app/actions.rs`, `src/ops.rs` and `src/props.rs`. Supporting other languages means
moving it to a message table first. Please open an issue to agree on the approach before
starting.

## Report a bug

Include the version (`monknux --version`), distribution, terminal and `$TERM`, what you
did and what happened. Attach a sample file if a preview is wrong, without private data.
Report security problems privately: see [SECURITY.md](SECURITY.md).

Contributions are licensed under the [MIT License](LICENSE).
