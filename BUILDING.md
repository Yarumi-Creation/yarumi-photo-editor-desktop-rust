# Building

You need a current stable Rust (1.92 or newer) and a C/C++ compiler.

- **Windows**: Visual Studio Build Tools with the C++ workload.
- **macOS**: `xcode-select --install`.
- **Debian, Ubuntu**: `sudo apt install build-essential pkg-config libfontconfig1-dev libxkbcommon-dev libwayland-dev libxkbcommon-x11-0`
- **Fedora**: `sudo dnf install gcc-c++ pkgconf-pkg-config fontconfig-devel libxkbcommon-devel wayland-devel libxkbcommon-x11`

```
cargo run --release -p yarumi-photo
```

`cargo run --release -p yarumi-photo -- picture.jpg` opens a file; `--develop` opens it to develop, `--software` leaves the graphics
card out.

## Checks

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

GPU tests are skipped with a message when there is no graphics card. `YARUMI_REQUIRE_GPU=1` makes them fail instead.

## Driving the window from a script

```
SLINT_EMIT_DEBUG_INFO=1 cargo build -p yarumi-photo --features slint/mcp
SLINT_MCP_PORT=9315 target/debug/yarumi-photo
```

Slint then answers on `http://127.0.0.1:9315/mcp`: element trees, clicks, keys, screenshots. `YARUMI_PHOTO_DATA` moves the data folder, and
`YARUMI_PHOTO_PICK` answers every file dialog with the given paths. Do not ship a build with that feature.

## Packages

| Script | Result in `dist/` |
| --- | --- |
| `scripts/package-windows.ps1` | zip and setup program |
| `scripts/package-linux.sh` | tar.gz, deb, and an AppImage if `APPIMAGETOOL` is set |
| `scripts/package-macos.sh` | dmg and zip |

`packaging/` holds the Arch, Fedora and Flatpak recipes. The *Packages* workflow builds, installs and starts all of them. A tag `v*` also
makes a **draft** release; a person publishes it.

Signing is optional and off without certificates: `YARUMI_SIGN_CERT_THUMBPRINT` on Windows, `YARUMI_MAC_SIGN_IDENTITY` on macOS. Unsigned builds
cause a warning on both systems.
