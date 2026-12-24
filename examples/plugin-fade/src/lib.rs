//! An example filter for Yarumi Photo; see docs/PLUGIN_DEVELOPMENT.md.

/// Memory the program may write to. It is never freed: the module lives for one run only.
#[unsafe(no_mangle)]
pub extern "C" fn alloc(bytes: usize) -> *mut f32 {
    vec![0f32; bytes.div_ceil(4)].leak().as_mut_ptr()
}

/// # Safety
/// The program passes addresses it got from `alloc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn render(pixels: *mut [f32; 4], width: usize, height: usize, params: *const f32, count: usize) -> i32 {
    if count != 1 {
        return 1;
    }
    let (pixels, amount) = unsafe { (std::slice::from_raw_parts_mut(pixels, width * height), *params) };
    for p in pixels {
        for c in &mut p[..3] {
            *c = *c * (1.0 - amount * 0.35) + amount * 0.18;
        }
    }
    0
}
