struct OutputUniforms {
    encoding_id: u32,
    dither_scale: f32,
    pad0: u32,
    pad1: u32,
};

@group(0) @binding(0) var<uniform> u: OutputUniforms;
@group(0) @binding(1) var tex_scaled: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn srgb_encode_channel(light: f32) -> f32 {
    let c = clamp(light, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn ign(coord: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(0.06711056 * coord.x + 0.00583715 * coord.y));
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(pos.xy);
    let linear = textureLoad(tex_scaled, coord, 0).rgb;
    let encoded = vec3<f32>(
        srgb_encode_channel(linear.r),
        srgb_encode_channel(linear.g),
        srgb_encode_channel(linear.b),
    );
    let dither = (ign(vec2<f32>(coord)) - 0.5) * u.dither_scale;
    let out_rgb = clamp(encoded + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(out_rgb, 1.0);
}
