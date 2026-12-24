//! Theme palettes; the default is black for AMOLED screens with a violet accent.

use slint::{Color, ComponentHandle};
use yarumi_ui::{MainWindow, Theme};

struct Palette {
    /// Background, panel, raised panel, control, border, text, dim text, faint text.
    colors: [u32; 8],
}

pub const THEMES: [&str; 3] = ["AMOLED black", "Dark", "Light"];
const PALETTES: [Palette; 3] = [
    Palette {
        colors: [
            0x000000, 0x050407, 0x0c0a11, 0x17131f, 0x221d2e, 0xe7e3f0, 0x9a93a8, 0x6a6378,
        ],
    },
    Palette {
        colors: [
            0x111015, 0x18161e, 0x1f1c27, 0x29252f, 0x2f2a39, 0xe7e3f0, 0x9c96a9, 0x6f697d,
        ],
    },
    Palette {
        colors: [
            0xf3f1f6, 0xffffff, 0xebe8f0, 0xdfdae7, 0xcdc6d9, 0x1b1724, 0x5a5366, 0x857e92,
        ],
    },
];

pub const ACCENTS: [(&str, u32); 6] = [
    ("Violet", 0x8b5cf6),
    ("Purple", 0xa855f7),
    ("Indigo", 0x6366f1),
    ("Magenta", 0xd946ef),
    ("Blue", 0x3b82f6),
    ("Teal", 0x14b8a6),
];

fn mix(a: u32, b: u32, t: f32) -> Color {
    let ch = |hex: u32, s: u32| ((hex >> s) & 0xff) as f32;
    let m = |s| (ch(a, s) * (1.0 - t) + ch(b, s) * t).round() as u8;
    Color::from_rgb_u8(m(16), m(8), m(0))
}

pub fn apply(ui: &MainWindow, theme: usize, accent: usize, font: f32) {
    let c = PALETTES[theme.min(PALETTES.len() - 1)].colors.map(|c| mix(c, c, 0.0));
    let bg = PALETTES[theme.min(PALETTES.len() - 1)].colors[0];
    let a = ACCENTS[accent.min(ACCENTS.len() - 1)].1;
    let g = ui.global::<Theme>();
    g.set_bg(c[0]);
    g.set_panel(c[1]);
    g.set_panel_alt(c[2]);
    g.set_raised(c[3]);
    g.set_border(c[4]);
    g.set_text(c[5]);
    g.set_text_dim(c[6]);
    g.set_text_faint(c[7]);
    g.set_accent(mix(a, a, 0.0));
    g.set_accent_dim(mix(a, bg, 0.58));
    g.set_fs(font.clamp(10.0, 18.0));
}
