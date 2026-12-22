// The subtitle pass (step 6 design, section 6.6): blends the premultiplied, sRGB-encoded canvas in linear light over
// the scaled picture, with 1.0 as SDR white. The f64 reference is `testing::blend_subtitles`.

struct SubtitleUniforms {
    // Canvas size over target size, per axis.
    ratio: vec2<f32>,
};

@group(0) @binding(0) var<uniform> u: SubtitleUniforms;
@group(0) @binding(1) var tex_canvas: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn srgb_decode(v: f32) -> f32 {
    if v <= 0.04045 {
        return v / 12.92;
    }
    return pow((v + 0.055) / 1.055, 2.4);
}

// The canvas texel at `at`, clamped to the edge, as stored.
fn texel(at: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(tex_canvas)) - 1;
    return textureLoad(tex_canvas, clamp(at, vec2<i32>(0), last), 0);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    // `pos` is the pixel centre, t + 0.5.
    let p = pos.xy * u.ratio - 0.5;
    let base = vec2<i32>(floor(p));
    let f = p - floor(p);
    let top = mix(texel(base), texel(base + vec2<i32>(1, 0)), f.x);
    let bottom = mix(texel(base + vec2<i32>(0, 1)), texel(base + vec2<i32>(1, 1)), f.x);
    let sample = mix(top, bottom, f.y);
    if sample.a == 0.0 {
        return vec4<f32>(0.0);
    }
    let c = min(sample.rgb / sample.a, vec3<f32>(1.0));
    let light = vec3<f32>(srgb_decode(c.r), srgb_decode(c.g), srgb_decode(c.b));
    return vec4<f32>(light * sample.a, sample.a);
}
