struct ConvertUniforms {
    yuv_to_rgb: mat3x3<f32>,
    gamut: mat3x3<f32>,
    norm_scale: vec4<f32>,
    norm_offset: vec4<f32>,
    tonemap: vec4<f32>,
    chroma_and_sdr: vec4<f32>,
    flags: vec4<u32>,
    chroma_bounds: vec4<f32>,
    crop_origin: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: ConvertUniforms;
@group(0) @binding(1) var tex_y: texture_2d<u32>;
@group(0) @binding(2) var tex_cb: texture_2d<u32>;
@group(0) @binding(3) var tex_cr: texture_2d<u32>;

const PQ_PEAK_NITS: f32 = 10000.0;
const PQ_M1: f32 = 0.1593017578125;
const PQ_M2: f32 = 78.84375;
const PQ_C1: f32 = 0.8359375;
const PQ_C2: f32 = 18.8515625;
const PQ_C3: f32 = 18.6875;

const HLG_A: f32 = 0.17883277;
const HLG_B: f32 = 0.28466892;
const HLG_C: f32 = 0.55991073;
const HLG_PEAK_NITS: f32 = 1000.0;
const HLG_GAMMA_MINUS_1: f32 = 0.2;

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

fn safe_pow(x: f32, e: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    return pow(x, e);
}

fn srgb_to_linear_channel(v: f32) -> f32 {
    let c = max(v, 0.0);
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn pq_to_nits_channel(v: f32) -> f32 {
    let c = clamp(v, 0.0, 1.0);
    if c <= 0.0 {
        return 0.0;
    }
    let p = pow(c, 1.0 / PQ_M2);
    let num = max(p - PQ_C1, 0.0);
    if num <= 0.0 {
        return 0.0;
    }
    return PQ_PEAK_NITS * pow(num / (PQ_C2 - PQ_C3 * p), 1.0 / PQ_M1);
}

fn pq_inverse(nits: f32) -> f32 {
    if nits <= 0.0 {
        return 0.0;
    }
    let y = pow(nits / PQ_PEAK_NITS, PQ_M1);
    return pow((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y), PQ_M2);
}

fn hlg_inverse_oetf(v: f32) -> f32 {
    let c = max(v, 0.0);
    if c <= 0.5 {
        return c * c / 3.0;
    }
    return (exp((c - HLG_C) / HLG_A) + HLG_B) / 12.0;
}

fn hlg_to_display(rgb: vec3<f32>) -> vec3<f32> {
    let scene = vec3<f32>(
        hlg_inverse_oetf(rgb.r),
        hlg_inverse_oetf(rgb.g),
        hlg_inverse_oetf(rgb.b),
    );
    let luma = dot(scene, vec3<f32>(0.2627, 0.6780, 0.0593));
    if luma <= 0.0 {
        return vec3<f32>(0.0);
    }
    let gain = HLG_PEAK_NITS * pow(luma, HLG_GAMMA_MINUS_1);
    return scene * gain;
}

fn tonemap_apply(rgb_nits: vec3<f32>) -> vec3<f32> {
    let brightest = max(rgb_nits.r, max(rgb_nits.g, rgb_nits.b));
    var gain = 1.0;
    if u.flags.w != 0u && brightest > 0.0 {
        let e = pq_inverse(brightest) / u.tonemap.w;
        if e > u.tonemap.x {
            let above = e - u.tonemap.x;
            let t = above / (1.0 - u.tonemap.x);
            let shoulder = u.tonemap.x + above / (1.0 + (u.tonemap.z - 1.0) * t);
            gain = pq_to_nits_channel(shoulder * u.tonemap.w) / brightest;
        }
    }
    return rgb_nits * (gain / u.chroma_and_sdr.z);
}

fn soft_clip(rgb: vec3<f32>) -> vec3<f32> {
    let luma = dot(rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    if luma <= 0.0 {
        return vec3<f32>(0.0);
    }
    if luma >= 1.0 {
        return vec3<f32>(1.0);
    }
    let lo = min(rgb.r, min(rgb.g, rgb.b));
    let hi = max(rgb.r, max(rgb.g, rgb.b));
    let low_scale = luma / max(luma - lo, luma);
    let high_scale = (1.0 - luma) / max(hi - luma, 1.0 - luma);
    let scale = min(low_scale, high_scale);
    return clamp(
        vec3<f32>(luma) + scale * (rgb - vec3<f32>(luma)),
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let coord = vec2<u32>(pos.xy) + u.crop_origin.xy;
    let y_raw = f32(textureLoad(tex_y, coord, 0).x);

    let sx = f32(1u << u.flags.y);
    let sy = f32(1u << u.flags.z);
    let cx = clamp(
        (f32(coord.x) - 0.5 * (sx - 1.0) - u.chroma_and_sdr.x) / sx,
        u.chroma_bounds.x,
        u.chroma_bounds.z,
    );
    let cy = clamp(
        (f32(coord.y) - 0.5 * (sy - 1.0) - u.chroma_and_sdr.y) / sy,
        u.chroma_bounds.y,
        u.chroma_bounds.w,
    );
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, u32(u.chroma_bounds.z));
    let y1 = min(y0 + 1u, u32(u.chroma_bounds.w));
    let fx = cx - f32(x0);
    let fy = cy - f32(y0);

    let cb_raw = load_bilinear(tex_cb, x0, x1, y0, y1, fx, fy);
    let cr_raw = load_bilinear(tex_cr, x0, x1, y0, y1, fx, fy);

    let ycbcr = vec3<f32>(y_raw, cb_raw, cr_raw) * u.norm_scale.xyz + u.norm_offset.xyz;
    let rgb_prime = u.yuv_to_rgb * ycbcr;

    var linear_rgb: vec3<f32>;
    switch u.flags.x {
        case 0u: {
            linear_rgb = vec3<f32>(
                safe_pow(rgb_prime.r, 2.4),
                safe_pow(rgb_prime.g, 2.4),
                safe_pow(rgb_prime.b, 2.4),
            );
        }
        case 1u: {
            linear_rgb = vec3<f32>(
                srgb_to_linear_channel(rgb_prime.r),
                srgb_to_linear_channel(rgb_prime.g),
                srgb_to_linear_channel(rgb_prime.b),
            );
        }
        case 2u: {
            linear_rgb = max(rgb_prime, vec3<f32>(0.0));
        }
        case 3u: {
            let nits = vec3<f32>(
                pq_to_nits_channel(rgb_prime.r),
                pq_to_nits_channel(rgb_prime.g),
                pq_to_nits_channel(rgb_prime.b),
            );
            linear_rgb = tonemap_apply(nits);
        }
        default: {
            let nits = hlg_to_display(rgb_prime);
            linear_rgb = tonemap_apply(nits);
        }
    }

    let bt709 = soft_clip(u.gamut * linear_rgb);
    return vec4<f32>(bt709, 1.0);
}
