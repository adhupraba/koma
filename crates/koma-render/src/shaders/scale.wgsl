struct ScaleUniforms {
    src_and_origin: vec4<u32>,
    size_and_mode: vec4<u32>,
    // [ambient level (f32 bits), glow on, target width, target height]
    glow: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: ScaleUniforms;
@group(0) @binding(1) var tex_src: texture_2d<f32>;
// The 48 x 24 ambient copy the glow in the bars is enlarged from (step 5 design, section 7.5).
@group(0) @binding(2) var tex_ambient: texture_2d<f32>;

const AMBIENT_CELLS: vec2<u32> = vec2<u32>(48u, 24u);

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

// Weights of the cubic B-spline for the four taps around a sample at fraction t past the second.
fn bspline(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    let s = 1.0 - t;
    return vec4<f32>(
        s * s * s,
        3.0 * t3 - 6.0 * t2 + 4.0,
        -3.0 * t3 + 3.0 * t2 + 3.0 * t + 1.0,
        t3,
    ) / 6.0;
}

fn srgb_encode(light: f32) -> f32 {
    let c = clamp(light, 0.0, 1.0);
    if c <= 0.0031308 {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn srgb_decode(v: f32) -> f32 {
    let c = max(v, 0.0);
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

// The glow at a bar pixel: the copy enlarged to the whole target with the B-spline, then the mock-up's blend
// decode(level * encode(c)) per channel. The f64 reference is `testing::reference_glow`.
fn glow_at(coord: vec2<u32>) -> vec3<f32> {
    let cells = vec2<f32>(AMBIENT_CELLS);
    let p = (vec2<f32>(coord) + 0.5) * cells / vec2<f32>(u.glow.zw) - 0.5;
    let base = vec2<i32>(floor(p));
    let wx = bspline(p.x - floor(p.x));
    let wy = bspline(p.y - floor(p.y));
    var light = vec3<f32>(0.0);
    for (var j = 0; j < 4; j++) {
        let y = clamp_i32(base.y - 1 + j, AMBIENT_CELLS.y);
        var row = vec3<f32>(0.0);
        for (var i = 0; i < 4; i++) {
            let x = clamp_i32(base.x - 1 + i, AMBIENT_CELLS.x);
            row += wx[i] * textureLoad(tex_ambient, vec2<u32>(x, y), 0).rgb;
        }
        light += wy[j] * row;
    }
    let level = bitcast<f32>(u.glow.x);
    return vec3<f32>(
        srgb_decode(level * srgb_encode(light.r)),
        srgb_decode(level * srgb_encode(light.g)),
        srgb_decode(level * srgb_encode(light.b)),
    );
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
        if u.glow.y == 1u {
            return vec4<f32>(glow_at(coord), 1.0);
        }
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
