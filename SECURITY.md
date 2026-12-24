# Security

Report problems privately through *Security → Report a vulnerability* on GitHub, not in a public issue. Only the latest version gets fixes.

What the program relies on:

- **Files** are untrusted. Decoders are Rust code, run with size limits, and a crash in one becomes an error message. Little CMS and
  SQLite are C code.
- **Plugins** are WebAssembly without imports: no files, network, clock or processes; memory and running time are limited.
- **AI models** are data for an interpreter in Rust. A model can be slow or give nonsense, but it is not program code.
- **Network**: used only when you choose *Look for a newer version*. Downloads come from GitHub over HTTPS and must match
  `SHA256SUMS` from the same release. The checksums are not signed, so this protects against damage, not against someone who
  controls the release.
- **Data** stays on the computer. There is no telemetry. Diagnostic reports are written to a file you choose.
- Installers work without administrator rights and only remove files they put there.
