# Contributing

Reports and code are welcome. Code you send is taken under the project's [MIT licence](LICENSE).

**Reporting a problem**: say what you did, what happened and what you expected. Settings → About → *Save a diagnostic report* writes a text file
with versions, graphics cards and the latest log lines. Read it before you attach it; it can contain file paths.

**Changing the code**

- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` must pass.
- Nothing may pretend to work. A missing feature is absent, or disabled with the reason.
- Originals are never written to. Losing bit depth, layers or profile needs a warning first.
- Everything that changes a document goes through `Editor`, so it can be undone.
- New pixel code needs a test with a result you can work out by hand. If the canvas shows it, the GPU and processor must agree.
- Comments say why, not what.
