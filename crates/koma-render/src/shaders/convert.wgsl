struct ConvertUniforms {
    yuv_to_rgb: mat3x3<f32>,
    gamut: mat3x3<f32>,
    norm_scale: vec4<f32>,
    norm_offset: vec4<f32>,
    tonemap: vec4<f32>,
    chroma_and_sdr: vec4<f32>,
    flags: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: ConvertUniforms;
@group(0) @binding(1) var tex_y: texture_2d<u32>;
@group(0) @binding(2) var tex_cb: texture_2d<u32>;
@group(0) @binding(3) var tex_cr: texture_2d<u32>;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn load_bilinear(
    tex: texture_2d<u32>,
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
    fx: f32,
    fy: f32,
) -> f32 {
    let s00 = f32(textureLoad(tex, vec2<u32>(x0, y0), 0).x);
    let s10 = f32(textureLoad(tex, vec2<u32>(x1, y0), 0).x);
    let s01 = f32(textureLoad(tex, vec2<u32>(x0, y1), 0).x);
    let s11 = f32(textureLoad(tex, vec2<u32>(x1, y1), 0).x);
    return mix(mix(s00, s10, fx), mix(s01, s11, fx), fy);
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(pos.xy);
    let y_raw = f32(textureLoad(tex_y, coord, 0).x);

    let chroma_dim = textureDimensions(tex_cb);
    let sx = f32(1u << u.flags.y);
    let sy = f32(1u << u.flags.z);
    let max_x = f32(chroma_dim.x - 1u);
    let max_y = f32(chroma_dim.y - 1u);
    let cx = clamp((f32(coord.x) - 0.5 * (sx - 1.0) - u.chroma_and_sdr.x) / sx, 0.0, max_x);
    let cy = clamp((f32(coord.y) - 0.5 * (sy - 1.0) - u.chroma_and_sdr.y) / sy, 0.0, max_y);
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, chroma_dim.x - 1u);
    let y1 = min(y0 + 1u, chroma_dim.y - 1u);
    let fx = cx - f32(x0);
    let fy = cy - f32(y0);

    let cb_raw = load_bilinear(tex_cb, x0, x1, y0, y1, fx, fy);
    let cr_raw = load_bilinear(tex_cr, x0, x1, y0, y1, fx, fy);

    let ycbcr = vec3<f32>(y_raw, cb_raw, cr_raw) * u.norm_scale.xyz + u.norm_offset.xyz;
    let rgb = u.yuv_to_rgb * ycbcr;
    return vec4<f32>(rgb, 1.0);
}
