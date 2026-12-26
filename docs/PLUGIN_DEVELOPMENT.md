# Writing plugins

A plugin is a program compiled to WebAssembly. It gets pixels, a drawing or a file, and numbers, and gives back others. It has no imports, so it cannot
reach other files, the network, the clock or other programs. Memory is limited to three times what it is given plus 64 MB, and a plugin that does
not finish is stopped. Plugins only run when you choose them; projects and drawings never start one.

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

## Filters

A manifest without `kind` is a filter for pixels. The module exports:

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

## Drawings and files

With `"api": 2` a manifest can have a `kind`:

| `kind` | Gets | Gives | Where |
| --- | --- | --- | --- |
| `objects` | the chosen objects as SVG | SVG that takes their place | Object menu |
| `shapes` | an empty SVG of the canvas's size | SVG that is added | Object menu |
| `import` | the bytes of a file | SVG that opens as a new document | File menu |
| `export` | the whole document as SVG | the bytes of the new file | File menu |

`import` and `export` also need `"extension": "abc"`. So path effects, generators of shapes and patterns, clean-up of a whole drawing (choose
everything first) and other file formats are all one kind of function, and any SVG library can be used. The module exports:

- `memory` and `alloc`, as above
- `convert(data: i32, length: i32, params: i32, count: i32) -> i64`: the address of the result in the upper 32 bits and its length in bytes in
  the lower ones; 0 when it failed

Text is UTF-8. Lengths are pixels of the canvas and colours sRGB. The SVG carries this program's own settings for live effects, text and shapes in attributes
of their own; objects that come back unchanged keep them. What comes back is read like any SVG file: scripts and links to outside are
dropped, and what is not supported is listed.

[`examples/plugin-echo`](../examples/plugin-echo) is a complete one. There is no Python or other scripting inside the program.
