// The glass backdrop (step 5 design, section 7.6): a 4 x 4 box reduction of the target-size linear picture, sRGB
// encoded, then a separable Gaussian in encoded values whose second pass dithers into the caller's 8-bit texture. The
// f64 reference is `testing::reference_glass`.

struct GlassUniforms {
    // [tap count, dither scale (f32 bits), 0, 0]
    info: vec4<u32>,
    // (offset in texels, weight, 0, 0): the centre first, then the folded one-side pairs (`blur::kernel`).
    taps: array<vec4<f32>, 37>,
};

@group(0) @binding(0) var<uniform> u: GlassUniforms;
// The pass's input: the scaled picture for the reduction, a quarter-size texture for the blur passes.
@group(0) @binding(1) var tex_in: texture_2d<f32>;
// Bilinear, clamped to the edge texel.
@group(0) @binding(2) var bilinear: sampler;

const MAX_TAPS: u32 = 37u;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn srgb_encode(light: f32) -> f32 {
    let c = clamp(light, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn ign(coord: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(0.06711056 * coord.x + 0.00583715 * coord.y));
}

// The average of the 4 x 4 target pixels under a quarter-size pixel, in linear light, then sRGB encoded. Pixels past
// the picture's last row or column are read as that row or column.
@fragment
fn fs_reduce(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(pos.xy);
    let last = textureDimensions(tex_in) - vec2<u32>(1u);
    var light = vec3<f32>(0.0);
    for (var j = 0u; j < 4u; j++) {
        for (var i = 0u; i < 4u; i++) {
            let p = min(coord * 4u + vec2<u32>(i, j), last);
            light += textureLoad(tex_in, p, 0).rgb;
        }
    }
    light = light / 16.0;
    return vec4<f32>(srgb_encode(light.r), srgb_encode(light.g), srgb_encode(light.b), 1.0);
}

// The Gaussian along `step` at the pixel centred at `pos`: the centre texel, then each folded pair as one bilinear
// fetch on either side. The loop has a constant bound and the tap count is clamped to it.
fn blur(pos: vec2<f32>, step: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(tex_in));
    let count = min(u.info.x, MAX_TAPS);
    var sum = u.taps[0].y * textureLoad(tex_in, vec2<u32>(pos), 0).rgb;
    for (var i = 1u; i < MAX_TAPS; i++) {
        if i >= count {
            break;
        }
        let tap = u.taps[i];
        let offset = step * tap.x;
        let ahead = textureSampleLevel(tex_in, bilinear, (pos + offset) / size, 0.0).rgb;
        let behind = textureSampleLevel(tex_in, bilinear, (pos - offset) / size, 0.0).rgb;
        sum += tap.y * (ahead + behind);
    }
    return sum;
}

@fragment
fn fs_horizontal(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(blur(pos.xy, vec2<f32>(1.0, 0.0)), 1.0);
}

@fragment
fn fs_vertical(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let encoded = blur(pos.xy, vec2<f32>(0.0, 1.0));
    let dither = (ign(floor(pos.xy)) - 0.5) * bitcast<f32>(u.info.y);
    let out_rgb = clamp(encoded + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(out_rgb, 1.0);
}
