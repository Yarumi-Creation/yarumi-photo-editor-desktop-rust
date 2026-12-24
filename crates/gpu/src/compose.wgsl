// Blends one layer (or a finished group) into a 256x256 premultiplied buffer.
// The maths mirrors crates/document/src/{blend,adjust,layer}.rs; tests compare the two.

struct Params {
    kind: u32,          // 0 pixels, 1 fill, 2 linear gradient, 3 radial gradient, 4 adjustment, 5 finished group
    blend: u32,
    atop: u32,
    hdr: u32,
    opacity: f32,
    density: f32,
    outside: f32,       // mask value where it has no tile
    adjust: u32,
    src_at: vec2<i32>,  // position of this tile's first pixel inside the 2x2 source tiles
    origin: vec2<i32>,  // the same pixel in layer coordinates
    src_bits: u32,      // which of the four source tiles exist
    mask_bits: u32,     // the same for the mask
    masked: u32,
    pad: u32,
    v: array<vec4<f32>, 4>,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var back: texture_2d<f32>;
@group(0) @binding(2) var s0: texture_2d<f32>;
@group(0) @binding(3) var s1: texture_2d<f32>;
@group(0) @binding(4) var s2: texture_2d<f32>;
@group(0) @binding(5) var s3: texture_2d<f32>;
@group(0) @binding(6) var m0: texture_2d<f32>;
@group(0) @binding(7) var m1: texture_2d<f32>;
@group(0) @binding(8) var m2: texture_2d<f32>;
@group(0) @binding(9) var m3: texture_2d<f32>;
@group(0) @binding(10) var<storage, read> table: array<vec4<f32>>;
@group(0) @binding(11) var dst: texture_storage_2d<rgba16float, write>;

fn param(i: u32) -> f32 { return p.v[i / 4u][i % 4u]; }

fn source(q: vec2<i32>) -> vec4<f32> {
    let a = q + p.src_at;
    let i = u32(a.x >> 8) + 2u * u32(a.y >> 8);
    if (p.src_bits & (1u << i)) == 0u { return vec4(0.0); }
    let c = a & vec2(255);
    switch i {
        case 0u: { return textureLoad(s0, c, 0); }
        case 1u: { return textureLoad(s1, c, 0); }
        case 2u: { return textureLoad(s2, c, 0); }
        default: { return textureLoad(s3, c, 0); }
    }
}

fn mask(q: vec2<i32>) -> f32 {
    if p.masked == 0u { return 1.0; }
    let a = q + p.src_at;
    let i = u32(a.x >> 8) + 2u * u32(a.y >> 8);
    var m = p.outside;
    if (p.mask_bits & (1u << i)) != 0u {
        let c = a & vec2(255);
        switch i {
            case 0u: { m = textureLoad(m0, c, 0).r; }
            case 1u: { m = textureLoad(m1, c, 0).r; }
            case 2u: { m = textureLoad(m2, c, 0).r; }
            default: { m = textureLoad(m3, c, 0).r; }
        }
    }
    return 1.0 - p.density * (1.0 - m);
}

fn lum(c: vec3<f32>) -> f32 { return dot(c, vec3(0.3, 0.59, 0.11)); }
fn hi(c: vec3<f32>) -> f32 { return max(max(c.r, c.g), c.b); }
fn lo(c: vec3<f32>) -> f32 { return min(min(c.r, c.g), c.b); }
fn clip_color(c0: vec3<f32>) -> vec3<f32> {
    let l = lum(c0);
    let n = lo(c0);
    let x = hi(c0);
    var c = c0;
    if n < 0.0 { c = l + (c - l) * l / (l - n); }
    if x > 1.0 { c = l + (c - l) * (1.0 - l) / (x - l); }
    return c;
}
fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> { return clip_color(c + (l - lum(c))); }
fn sat(c: vec3<f32>) -> f32 { return hi(c) - lo(c); }
fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let r = sat(c);
    if r > 0.0 { return (c - lo(c)) * s / r; }
    return vec3(0.0);
}
fn screen(b: f32, s: f32) -> f32 { return b + s - b * s; }
fn hard(b: f32, s: f32) -> f32 {
    if s <= 0.5 { return b * 2.0 * s; }
    return screen(b, 2.0 * s - 1.0);
}
fn burn(b: f32, s: f32) -> f32 {
    if b >= 1.0 { return 1.0; }
    if s <= 0.0 { return 0.0; }
    return 1.0 - min((1.0 - b) / s, 1.0);
}
fn dodge(b: f32, s: f32) -> f32 {
    if b <= 0.0 { return 0.0; }
    if s >= 1.0 { return 1.0; }
    return min(b / (1.0 - s), 1.0);
}
fn soft(b: f32, s: f32) -> f32 {
    if s <= 0.5 { return b - (1.0 - 2.0 * s) * b * (1.0 - b); }
    var d = sqrt(max(b, 0.0));
    if b <= 0.25 { d = ((16.0 * b - 12.0) * b + 4.0) * b; }
    return b + (2.0 * s - 1.0) * (d - b);
}
fn blend(mode: u32, b: vec3<f32>, s: vec3<f32>) -> vec3<f32> {
    switch mode {
        case 1u: { return min(b, s); }
        case 2u: { return b * s; }
        case 3u: { return vec3(burn(b.r, s.r), burn(b.g, s.g), burn(b.b, s.b)); }
        case 4u: { return max(b + s - 1.0, vec3(0.0)); }
        case 5u: { return max(b, s); }
        case 6u: { return b + s - b * s; }
        case 7u: { return vec3(dodge(b.r, s.r), dodge(b.g, s.g), dodge(b.b, s.b)); }
        case 8u: { return select(min(b + s, vec3(1.0)), b + s, p.hdr != 0u); }
        case 9u: { return vec3(hard(s.r, b.r), hard(s.g, b.g), hard(s.b, b.b)); }
        case 10u: { return vec3(soft(b.r, s.r), soft(b.g, s.g), soft(b.b, s.b)); }
        case 11u: { return vec3(hard(b.r, s.r), hard(b.g, s.g), hard(b.b, s.b)); }
        case 12u: { return abs(b - s); }
        case 13u: { return b + s - 2.0 * b * s; }
        case 14u: { return set_lum(set_sat(s, sat(b)), lum(b)); }
        case 15u: { return set_lum(set_sat(b, sat(s)), lum(b)); }
        case 16u: { return set_lum(s, lum(b)); }
        case 17u: { return set_lum(b, lum(s)); }
        case 18u: { let o = max(b + 2.0 * s - 1.0, vec3(0.0)); return select(min(o, vec3(1.0)), o, p.hdr != 0u); }
        default: { return s; }
    }
}

fn curve(ch: u32, x: f32) -> f32 {
    let last = 1023u;
    if x > 1.0 {
        let a = table[last - 1u][ch];
        let b = table[last][ch];
        return b + (x - 1.0) * (b - a) * 1023.0;
    }
    let f = max(x, 0.0) * 1023.0;
    let i = min(u32(f), last - 1u);
    return mix(table[i][ch], table[i + 1u][ch], f - f32(i));
}
fn cube_at(c: vec3<u32>, n: u32) -> vec3<f32> { return table[c.x + n * (c.y + n * c.z)].rgb; }
fn cube(c: vec3<f32>) -> vec3<f32> {
    let n = u32(p.v[0].y);
    let f = clamp(c, vec3(0.0), vec3(1.0)) * f32(n - 1u);
    let i = min(vec3<u32>(f), vec3(n - 2u));
    let t = f - vec3<f32>(i);
    let a = mix(mix(cube_at(i, n), cube_at(i + vec3(1u, 0u, 0u), n), t.x),
                mix(cube_at(i + vec3(0u, 1u, 0u), n), cube_at(i + vec3(1u, 1u, 0u), n), t.x), t.y);
    let b = mix(mix(cube_at(i + vec3(0u, 0u, 1u), n), cube_at(i + vec3(1u, 0u, 1u), n), t.x),
                mix(cube_at(i + vec3(0u, 1u, 1u), n), cube_at(i + vec3(1u, 1u, 1u), n), t.x), t.y);
    return mix(a, b, t.z);
}
fn wrap(x: f32, m: f32) -> f32 { return x - m * floor(x / m); }
fn to_hsl(c: vec3<f32>) -> vec3<f32> {
    let mx = hi(c);
    let d = mx - lo(c);
    let l = (mx + lo(c)) / 2.0;
    if d <= 1e-7 { return vec3(0.0, 0.0, l); }
    let s = d / max(1.0 - abs(2.0 * l - 1.0), 1e-6);
    var h = (c.r - c.g) / d + 4.0;
    if mx == c.r { h = (c.g - c.b) / d; } else if mx == c.g { h = (c.b - c.r) / d + 2.0; }
    return vec3(wrap(h / 6.0, 1.0), s, l);
}
fn from_hsl(c: vec3<f32>) -> vec3<f32> {
    let a = c.y * min(c.z, 1.0 - c.z);
    let k = vec3(wrap(c.x * 12.0, 12.0), wrap(8.0 + c.x * 12.0, 12.0), wrap(4.0 + c.x * 12.0, 12.0));
    return c.z - a * clamp(min(k - 3.0, 9.0 - k), vec3(-1.0), vec3(1.0));
}
fn adjusted(c: vec3<f32>) -> vec3<f32> {
    let v = p.v;
    var o = c;
    switch p.adjust {
        case 1u, 2u, 3u: { o = vec3(curve(0u, c.r), curve(1u, c.g), curve(2u, c.b)); }
        case 4u: { o = pow(max(c * v[0].x + v[0].y, vec3(0.0)), vec3(v[0].z)); }
        case 5u: {
            var h = to_hsl(c);
            h.x = wrap(h.x + v[0].x, 1.0);
            h.y = min(h.y * select(1.0 + v[0].y, 1.0 / (1.0 - v[0].y * 0.99), v[0].y > 0.0), 1.0);
            o = mix(from_hsl(h), vec3(select(0.0, 1.0, v[0].z > 0.0)), abs(v[0].z));
        }
        case 6u: {
            let l = lum(c);
            o = l + (c - l) * (1.0 + v[0].x * (1.0 - min(sat(c), 1.0))) * (1.0 + v[0].y);
        }
        case 7u: {
            let l = clamp(lum(c), 0.0, 1.0);
            let sh = (1.0 - l) * (1.0 - l);
            let hl = l * l;
            let md = 1.0 - sh - hl;
            o = c + 0.5 * (vec3(v[0].x, v[0].y, v[0].z) * sh + vec3(v[0].w, v[1].x, v[1].y) * md
                + vec3(v[1].z, v[1].w, v[2].x) * hl);
        }
        case 8u: {
            let g = dot(c, v[0].xyz);
            o = mix(vec3(g), g * vec3(1.08, 0.93, 0.72), v[0].w);
        }
        case 9u: {
            o = vec3(dot(c, v[0].xyz), dot(c, vec3(v[0].w, v[1].x, v[1].y)), dot(c, vec3(v[1].z, v[1].w, v[2].x)));
        }
        case 10u: { o = 1.0 - c; }
        case 11u: { o = floor(clamp(c, vec3(0.0), vec3(0.99999)) * v[0].x) / (v[0].x - 1.0); }
        case 12u: { o = vec3(select(0.0, 1.0, lum(c) >= v[0].x)); }
        case 13u: { o = mix(v[0].xyz, vec3(v[0].w, v[1].x, v[1].y), clamp(lum(c), 0.0, 1.0)); }
        case 14u: { o = blend(17u, mix(c, c * v[0].xyz, v[0].w), c); }
        case 15u: { if v[0].y >= 2.0 { o = mix(c, cube(c), v[0].x); } }
        default: {}
    }
    o = max(o, vec3(0.0));
    return select(min(o, vec3(1.0)), o, p.hdr != 0u);
}

@compute @workgroup_size(8, 8)
fn compose(@builtin(global_invocation_id) id: vec3<u32>) {
    let q = vec2<i32>(id.xy);
    let b = textureLoad(back, q, 0);
    let cb = select(vec3(0.0), b.rgb / max(b.a, 1e-12), b.a > 0.0);
    var s = vec4(0.0);
    switch p.kind {
        case 0u: { s = source(q); }
        case 1u: { s = p.v[0]; }
        case 2u, 3u: {
            let at = vec2<f32>(q + p.origin) + 0.5 - p.v[2].xy;
            let d = p.v[2].zw - p.v[2].xy;
            let len2 = max(dot(d, d), 1e-6);
            let t = select(dot(at, d) / len2, sqrt(dot(at, at) / len2), p.kind == 3u);
            s = mix(p.v[0], p.v[1], clamp(t, 0.0, 1.0));
        }
        case 4u: { if b.a > 0.0 { s = vec4(adjusted(cb), 1.0); } }
        default: {
            // Finished groups are bound as source tile 0, premultiplied.
            s = textureLoad(s0, q, 0);
            s = vec4(s.rgb / max(s.a, 1e-12), s.a);
        }
    }
    let sa = s.a * p.opacity * mask(q);
    if sa <= 0.0 {
        textureStore(dst, q, b);
        return;
    }
    let mixed = blend(p.blend, cb, s.rgb);
    var o = vec4(sa * b.a * mixed + (1.0 - sa) * b.rgb, b.a);
    if p.atop == 0u {
        o = vec4(o.rgb + sa * (1.0 - b.a) * s.rgb, sa + b.a * (1.0 - sa));
    }
    textureStore(dst, q, o);
}
