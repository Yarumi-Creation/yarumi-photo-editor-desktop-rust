// Draws the visible part of the canvas. The maths mirrors crates/gpu/src/software.rs.
struct View {
    // Screen pixel to canvas pixel: x' = m.xy * x + ..., column vectors.
    mx: vec2<f32>,
    my: vec2<f32>,
    t: vec2<f32>,
    size: vec2<f32>,     // canvas
    grid0: vec2<i32>,    // first cached tile in the table, in tiles of this level
    grid: vec2<i32>,     // table size
    level: i32,
    nearest: u32,
    flags: u32,          // 1 linear input, 2 selection, 4 clipping warning, 8 grid, 16 selection as overlay
    phase: f32,
    background: vec4<f32>,
    check_a: vec4<f32>,
    check_b: vec4<f32>,
    overlay: vec4<f32>,
    sel_scale: vec2<f32>,
    grid_step: f32,
    split: f32,          // screen x left of which the "before" picture shows; negative when off
}
@group(0) @binding(0) var<uniform> v: View;
@group(0) @binding(1) var<storage, read> slots: array<u32>;
@group(0) @binding(2) var cache: texture_2d_array<f32>;
@group(0) @binding(3) var lut: texture_3d<f32>;
@group(0) @binding(4) var sel: texture_2d<f32>;
@group(0) @binding(5) var smp: sampler;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4(p * 2.0 - 1.0, 0.0, 1.0);
}

fn texel(q0: vec2<i32>) -> vec4<f32> {
    let edge = vec2<i32>(ceil(v.size / f32(1 << u32(v.level)))) - 1;
    let q = clamp(q0, vec2(0), edge);
    let t = (q >> vec2(8u)) - v.grid0;
    if any(t < vec2(0)) || any(t >= v.grid) { return vec4(0.0); }
    let s = slots[t.x + t.y * v.grid.x];
    if s == 0xffffffffu { return vec4(0.0); }
    return textureLoad(cache, q & vec2(255), i32(s), 0);
}

fn selected(c: vec2<f32>) -> f32 {
    if any(c < vec2(0.0)) || any(c >= v.size) { return 0.0; }
    return textureSampleLevel(sel, smp, c * v.sel_scale, 0.0).r;
}

fn encode(c: vec3<f32>) -> vec3<f32> {
    let x = max(c, vec3(0.0));
    return select(1.055 * pow(x, vec3(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3(0.0031308));
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let c = v.mx * pos.x + v.my * pos.y + v.t;
    var o = v.background.rgb;
    if all(c >= vec2(0.0)) && all(c < v.size) {
        let l = c / f32(1 << u32(v.level));
        var s: vec4<f32>;
        if v.nearest != 0u {
            s = texel(vec2<i32>(floor(l)));
        } else {
            let f = l - 0.5;
            let i = vec2<i32>(floor(f));
            let w = f - floor(f);
            s = mix(mix(texel(i), texel(i + vec2(1, 0)), w.x), mix(texel(i + vec2(0, 1)), texel(i + vec2(1, 1)), w.x), w.y);
        }
        var rgb = s.rgb / max(s.a, 1e-6);
        let over = any(rgb > vec3(1.0001)) || all(rgb >= vec3(0.9995));
        if (v.flags & 1u) != 0u { rgb = encode(rgb); }
        rgb = clamp(rgb, vec3(0.0), vec3(1.0));
        rgb = textureSampleLevel(lut, smp, (rgb * 32.0 + 0.5) / 33.0, 0.0).rgb;
        let ch = floor(pos.xy / 8.0);
        let check = select(v.check_a.rgb, v.check_b.rgb, (i32(ch.x) + i32(ch.y)) % 2 != 0);
        o = mix(check, rgb, clamp(s.a, 0.0, 1.0));
        if (v.flags & 4u) != 0u && s.a > 0.0 {
            if over { o = vec3(1.0, 0.1, 0.1); }
            if all(s.rgb / s.a <= vec3(0.0005)) { o = vec3(0.1, 0.3, 1.0); }
        }
        if (v.flags & 8u) != 0u {
            let px = length(v.mx);
            let g = abs(fract(c / v.grid_step + 0.5) - 0.5) * v.grid_step;
            if min(g.x, g.y) < px * 0.5 { o = mix(o, vec3(0.55, 0.36, 0.96), 0.45); }
        }
    }
    if (v.flags & 16u) != 0u {
        o = mix(o, v.overlay.rgb, v.overlay.a * (1.0 - selected(c)) * f32(all(c >= vec2(0.0)) && all(c < v.size)));
    } else if (v.flags & 2u) != 0u {
        let a = selected(c + v.mx * 0.75);
        let b = selected(c - v.mx * 0.75);
        let d = selected(c + v.my * 0.75);
        let e = selected(c - v.my * 0.75);
        if max(max(a, b), max(d, e)) >= 0.5 && min(min(a, b), min(d, e)) < 0.5 {
            let k = fract((pos.x + pos.y) / 8.0 - v.phase);
            o = vec3(select(0.0, 1.0, k < 0.5));
        }
    }
    return vec4(o, 1.0);
}
