# Measured speed

One computer: AMD Ryzen 5 5600G, NVIDIA GTX 1080 Ti, Windows 11, release build. Other computers were not measured.

## Brush strokes

Document of 8000 × 6000 pixels, 16 bits, a pen reporting 240 times a second (4.2 ms between reports). Milliseconds to work in one report,
without drawing the window.

| Brush, size in pixels | Median | 95 % |
| --- | --- | --- |
| Round, 20 | 0.64 | 0.94 |
| Round, 100 | 1.05 | 1.50 |
| Round, 500 | – | 5.44 |
| Round, 1000 | – | 14.28 |
| Chalk on paper, 100 | 1.43 | 2.15 |
| Bristles with a second tip, 300 | 3.19 | 5.32 |
| Spray, 200 | 0.77 | 1.18 |
| Oil, 60 | 2.89 | 3.87 |
| Oil, 200 | 4.49 | 7.99 |
| Watercolour, 200 | 10.17 | 12.52 |
| Kaleidoscope of 8, 60 | 6.87 | 9.01 |

Watercolour needs another 74 ms when the stroke ends. Brushes above about 4 ms fall behind such a pen on a long fast stroke and catch up
afterwards. Repeat with `cargo test --release -p yarumi-document speed -- --ignored --nocapture`.

## Time-lapse, animation and pages

| Work | Time |
| --- | --- |
| First time-lapse picture of 8000 × 6000 | 0.23 s, in the background |
| Next one after a stroke of 1500 × 100, without writing the file | 8 ms, in the background |
| One frame of 1920 × 1080 with two layers, drawn by the processor | 30 ms |
| PDF of four empty-panel pages of 3154 × 4417 | 3.5 s |

Repeat the first three with `cargo test --release -p yarumi-photo speed_of -- --ignored --nocapture`.
