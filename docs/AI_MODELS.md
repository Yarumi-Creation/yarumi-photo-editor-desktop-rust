# AI models

No model comes with the program, none is downloaded, and pictures never leave the computer. You can add neural networks you have
as ONNX files. They run on the processor through [tract](https://github.com/sonos/tract).

A model is a folder with the network and a `model.json`. Add it in Settings → AI models; it then appears in the Models menu.

```json
{
  "name": "Select subject",
  "task": "select",
  "file": "network.onnx",
  "size": [320, 320],
  "mean": [0.485, 0.456, 0.406],
  "std": [0.229, 0.224, 0.225],
  "normalize": true,
  "license": "Apache-2.0",
  "source": "where you got it"
}
```

| Field | Meaning |
| --- | --- |
| `task` | `select`: the first output channel becomes the selection. `image`: the output is a picture and becomes a new layer |
| `size` | width and height of the input, which must be `1 × 3 × height × width` in RGB |
| `mean`, `std` | subtracted and divided by, per channel; default 0 and 1 |
| `range` | numbers run from 0 to this; default 1, some networks want 255 |
| `scale` | how much larger the output is than the input; a result larger than the picture opens as a new document |
| `sigmoid`, `normalize` | finish the output with the logistic function, or stretch it to 0..1 |
| `output` | which output to use; default the first |

`image` networks work tile by tile with overlap, so pictures can be any size. Inputs are sRGB with 0 to 1; values above white are
clipped, which matters for 32-bit documents.

Operators tract does not know give an error message. Check the licence of a model before you use or share it.
