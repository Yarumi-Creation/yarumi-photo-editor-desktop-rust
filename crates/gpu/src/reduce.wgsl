// Averages a finished 256x256 tile down by 2^level into its place in the display cache.
struct Params {
    at: vec2<i32>,      // destination pixel inside the cache tile
    slot: i32,
    factor: i32,
    inside: vec2<i32>,  // how much of this tile lies on the canvas
    pad: vec2<i32>,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d_array<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn reduce(@builtin(global_invocation_id) id: vec3<u32>) {
    let q = vec2<i32>(id.xy);
    if any(q >= vec2(256 / p.factor)) { return; }
    let a = q * p.factor;
    let b = min(a + p.factor, p.inside);
    var sum = vec4(0.0);
    for (var y = a.y; y < b.y; y++) {
        for (var x = a.x; x < b.x; x++) {
            sum += textureLoad(src, vec2(x, y), 0);
        }
    }
    let n = max((b.x - a.x) * (b.y - a.y), 1);
    textureStore(dst, q + p.at, p.slot, sum / f32(n));
}
