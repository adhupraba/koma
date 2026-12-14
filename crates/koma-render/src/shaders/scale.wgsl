struct ScaleUniforms {
    src_and_origin: vec4<u32>,
    size_and_mode: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: ScaleUniforms;
@group(0) @binding(1) var tex_src: texture_2d<f32>;

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> @builtin(position) vec4<f32> {
    let x = f32((vid & 1u) << 2u) - 1.0;
    let y = f32((vid & 2u) << 1u) - 1.0;
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn catmull_rom(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4<f32>(
        -t + 2.0 * t2 - t3,
        2.0 - 5.0 * t2 + 3.0 * t3,
        t + 4.0 * t2 - 3.0 * t3,
        -t2 + t3,
    );
}

fn clamp_i32(i: i32, limit: u32) -> u32 {
    return u32(clamp(i, 0, i32(limit - 1u)));
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(pos.xy);
    let src_w = u.src_and_origin.x;
    let src_h = u.src_and_origin.y;
    let rx = u.src_and_origin.z;
    let ry = u.src_and_origin.w;
    let rw = u.size_and_mode.x;
    let rh = u.size_and_mode.y;
    let mode = u.size_and_mode.z;

    if coord.x < rx || coord.x >= rx + rw || coord.y < ry || coord.y >= ry + rh {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }

    let lx = coord.x - rx;
    let ly = coord.y - ry;

    if mode == 0u {
        let cu = clamp((f32(lx) + 0.5) * f32(src_w) / f32(rw) - 0.5, 0.0, f32(src_w - 1u));
        let cv = clamp((f32(ly) + 0.5) * f32(src_h) / f32(rh) - 0.5, 0.0, f32(src_h - 1u));
        let x0 = u32(floor(cu));
        let y0 = u32(floor(cv));
        let x1 = min(x0 + 1u, src_w - 1u);
        let y1 = min(y0 + 1u, src_h - 1u);
        let fx = cu - f32(x0);
        let fy = cv - f32(y0);
        let s00 = textureLoad(tex_src, vec2<u32>(x0, y0), 0).rgb;
        let s10 = textureLoad(tex_src, vec2<u32>(x1, y0), 0).rgb;
        let s01 = textureLoad(tex_src, vec2<u32>(x0, y1), 0).rgb;
        let s11 = textureLoad(tex_src, vec2<u32>(x1, y1), 0).rgb;
        let rgb = mix(mix(s00, s10, fx), mix(s01, s11, fx), fy);
        return vec4<f32>(rgb, 1.0);
    }

    if mode == 1u {
        let cu = (f32(lx) + 0.5) * f32(src_w) / f32(rw) - 0.5;
        let base = i32(floor(cu));
        let w = catmull_rom(cu - floor(cu));
        let s0 = textureLoad(tex_src, vec2<u32>(clamp_i32(base - 1, src_w), ly), 0).rgb;
        let s1 = textureLoad(tex_src, vec2<u32>(clamp_i32(base, src_w), ly), 0).rgb;
        let s2 = textureLoad(tex_src, vec2<u32>(clamp_i32(base + 1, src_w), ly), 0).rgb;
        let s3 = textureLoad(tex_src, vec2<u32>(clamp_i32(base + 2, src_w), ly), 0).rgb;
        let rgb = w.x * s0 + w.y * s1 + w.z * s2 + w.w * s3;
        return vec4<f32>(rgb, 1.0);
    }

    let cv = (f32(ly) + 0.5) * f32(src_h) / f32(rh) - 0.5;
    let base = i32(floor(cv));
    let w = catmull_rom(cv - floor(cv));
    let s0 = textureLoad(tex_src, vec2<u32>(lx, clamp_i32(base - 1, src_h)), 0).rgb;
    let s1 = textureLoad(tex_src, vec2<u32>(lx, clamp_i32(base, src_h)), 0).rgb;
    let s2 = textureLoad(tex_src, vec2<u32>(lx, clamp_i32(base + 1, src_h)), 0).rgb;
    let s3 = textureLoad(tex_src, vec2<u32>(lx, clamp_i32(base + 2, src_h)), 0).rgb;
    let rgb = w.x * s0 + w.y * s1 + w.z * s2 + w.w * s3;
    return vec4<f32>(rgb, 1.0);
}
