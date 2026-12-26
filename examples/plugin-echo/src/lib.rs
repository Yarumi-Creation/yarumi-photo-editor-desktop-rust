//! An example plugin that changes objects; see docs/PLUGIN_DEVELOPMENT.md.

use std::fmt::Write;

/// Memory the program may write to. It is never freed: the module lives for one run only.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(bytes: usize) -> *mut f32 {
    vec![0f32; bytes.div_ceil(4)].leak().as_mut_ptr()
}

/// # Safety
/// The program passes addresses it got from `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn convert(data: *const u8, length: usize, params: *const f32, count: usize) -> u64 {
    let (data, params) = unsafe {
        (
            std::slice::from_raw_parts(data, length),
            std::slice::from_raw_parts(params, count),
        )
    };
    let Some(made) = std::str::from_utf8(data).ok().and_then(|t| echo(t, params)) else {
        return 0;
    };
    let made = made.leak();
    (made.as_ptr() as u64) << 32 | made.len() as u64
}

/// Everything between `<svg …>` and `</svg>` again and again, the faintest first.
fn echo(svg: &str, params: &[f32]) -> Option<String> {
    let &[copies, x, y] = params else { return None };
    let copies = copies.round().max(1.0);
    let open = svg.find("<svg")?;
    let start = open + svg[open..].find('>')? + 1;
    let end = svg.rfind("</svg>")?;
    let mut out = svg[..start].to_string();
    for i in (1..=copies as u32).rev() {
        let (i, inner) = (i as f32, &svg[start..end]);
        let faint = 0.7 * (1.0 - (i - 1.0) / copies);
        let _ = write!(out, "<g transform=\"translate({} {})\" opacity=\"{faint}\">{inner}</g>", x * i, y * i);
    }
    out += &svg[start..];
    Some(out)
}
