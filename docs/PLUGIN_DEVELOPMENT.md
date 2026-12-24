# Writing plugins

A plugin is a filter compiled to WebAssembly. It gets pixels and numbers and changes the pixels. It has no imports, so it cannot
reach files, the network, the clock or other programs. Memory is limited to three times the picture plus 64 MB, and a plugin that does
not finish is stopped.

A plugin is a folder with `plugin.json` and the module:

```json
{
  "api": 1,
  "name": "Fade",
  "version": "1.0",
  "author": "You",
  "description": "Lifts the blacks and lowers the whites.",
  "wasm": "fade.wasm",
  "params": [{ "label": "Amount", "min": 0, "max": 1, "default": 0.3 }]
}
```

The module exports:

- `memory`
- `alloc(bytes: i32) -> i32`: the address of free memory, or 0
- `render(pixels: i32, width: i32, height: i32, params: i32, count: i32) -> i32`: 0 on success

Pixels are `f32` red, green, blue, alpha, row by row, with straight alpha, in the document's own numbers. Parameters are `f32` in the
order of the manifest. Change the pixels in place.

[`examples/plugin-fade`](../examples/plugin-fade) is a complete plugin in Rust:

```
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown --manifest-path examples/plugin-fade/Cargo.toml
```

Copy the `.wasm` file from `target/wasm32-unknown-unknown/release` next to `plugin.json`, then choose Settings → Plugins → Add a plugin.

The program applies the selection, undo and layer offset; a plugin sees the layer cut to the canvas. Modules are interpreted, not
compiled, so expect them to be some ten times slower than native code.
