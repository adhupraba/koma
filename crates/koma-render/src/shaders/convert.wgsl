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
    stats: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: ConvertUniforms;
@group(0) @binding(1) var tex_y: texture_2d<u32>;
@group(0) @binding(2) var tex_cb: texture_2d<u32>;
@group(0) @binding(3) var tex_cr: texture_2d<u32>;
@group(1) @binding(0) var converted: texture_storage_2d<rgba16float, write>;
@group(1) @binding(1) var<storage, read_write> histogram: array<atomic<u32>, 1024>;
// One vec4 per tile and ambient cell it may overlap: R, G, B in fixed point and the pixel count (step 5 design, 7.4).
@group(1) @binding(2) var<storage, read_write> partials: array<vec4<u32>>;

var<workgroup> tile_histogram: array<atomic<u32>, 1024>;
// The tile's sums per ambient cell it overlaps (at most 5 x 5 cells), four words per cell as in `partials`;
// each invocation flushes its private running sum into them (step 5 design, 7.4).
var<workgroup> tile_cells: array<atomic<u32>, 100>;

// One workgroup of 16 x 16 invocations converts a 64 x 64 tile, 4 x 4 pixels per invocation (step 5 design, 7.4).
const TILE: u32 = 64u;
const LANES: u32 = 16u;
const HISTOGRAM_BINS: u32 = 1024u;
const AMBIENT_CELLS: vec2<u32> = vec2<u32>(48u, 24u);
const TILE_CELLS: u32 = 5u;
const FIXED_POINT_SCALE: f32 = 65536.0;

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

/// The non-linear R'G'B' of the source at `coord` (in coded pixels), before the transfer function.
fn source_rgb_prime(coord: vec2<u32>) -> vec3<f32> {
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
    return u.yuv_to_rgb * ycbcr;
}

fn to_bt709(rgb_prime: vec3<f32>) -> vec3<f32> {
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
    return soft_clip(u.gamut * linear_rgb);
}

fn fixed_point(light: f32) -> u32 {
    return u32(clamp(light, 0.0, 1.0) * FIXED_POINT_SCALE + 0.5);
}

/// Adds one invocation's private running sum for `cell` to the tile's workgroup atomics (step 5 design, 7.4).
fn flush_cell(cell: vec2<u32>, sum: vec3<u32>, count: u32) {
    let base = (cell.y * TILE_CELLS + cell.x) * 4u;
    atomicAdd(&tile_cells[base], sum.r);
    atomicAdd(&tile_cells[base + 1u], sum.g);
    atomicAdd(&tile_cells[base + 2u], sum.b);
    atomicAdd(&tile_cells[base + 3u], count);
}

@compute @workgroup_size(16, 16)
fn cs_main(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    // Workgroup memory starts zeroed, so the tile histogram needs no clearing.
    let counting = u.stats.x == 1u;
    let summing = u.stats.y == 1u;
    let size = textureDimensions(converted);
    let tile_origin = group.xy * TILE;
    // The first ambient cell the tile overlaps; every pixel belongs to cell pixel * 48 / width (and so down).
    let first_cell = tile_origin * AMBIENT_CELLS / size;
    let origin = tile_origin + local.xy;
    // Each invocation accumulates its ambient sums privately and flushes them atomically only when the
    // cell changes and once after the loop (step 5 design, 7.4). An invocation visits at most 16 pixels
    // (16 x 65536 per channel), and a tile cell receives at most 4096 pixels x 65536 = 2^28 < 2^32.
    // Each invocation computes the cells of its four columns once and the cell of each row once per row, not per pixel.
    var sum = vec3<u32>(0u);
    var sum_count = 0u;
    var sum_cell = vec2<u32>(0u);
    var cell_x: array<u32, TILE / LANES>;
    if summing {
        for (var i = 0u; i < TILE / LANES; i++) {
            cell_x[i] = min(
                (origin.x + i * LANES) * AMBIENT_CELLS.x / size.x - first_cell.x,
                TILE_CELLS - 1u,
            );
        }
    }
    for (var j = 0u; j < TILE / LANES; j++) {
        var cell_y = 0u;
        if summing {
            cell_y = min(
                (origin.y + j * LANES) * AMBIENT_CELLS.y / size.y - first_cell.y,
                TILE_CELLS - 1u,
            );
        }
        for (var i = 0u; i < TILE / LANES; i++) {
            let pixel = origin + vec2<u32>(i, j) * LANES;
            if pixel.x < size.x && pixel.y < size.y {
                let rgb_prime = source_rgb_prime(pixel + u.crop_origin.xy);
                let rgb = to_bt709(rgb_prime);
                textureStore(converted, pixel, vec4<f32>(rgb, 1.0));
                if counting {
                    let signal = clamp(max(rgb_prime.r, max(rgb_prime.g, rgb_prime.b)), 0.0, 1.0);
                    let bin = min(u32(signal * f32(HISTOGRAM_BINS)), HISTOGRAM_BINS - 1u);
                    atomicAdd(&tile_histogram[bin], 1u);
                }
                if summing {
                    let cell = vec2<u32>(cell_x[i], cell_y);
                    if sum_count != 0u && any(cell != sum_cell) {
                        flush_cell(sum_cell, sum, sum_count);
                        sum = vec3<u32>(0u);
                        sum_count = 0u;
                    }
                    sum_cell = cell;
                    sum += vec3<u32>(fixed_point(rgb.r), fixed_point(rgb.g), fixed_point(rgb.b));
                    sum_count += 1u;
                }
            }
        }
    }
    if summing && sum_count != 0u {
        flush_cell(sum_cell, sum, sum_count);
    }
    workgroupBarrier();
    if counting {
        // Each of the 256 lanes adds four bins of the tile, and only the non-zero ones, to the frame's histogram.
        for (var k = 0u; k < HISTOGRAM_BINS / (LANES * LANES); k++) {
            let bin = lane * (HISTOGRAM_BINS / (LANES * LANES)) + k;
            let count = atomicLoad(&tile_histogram[bin]);
            if count != 0u {
                atomicAdd(&histogram[bin], count);
            }
        }
    }
    if summing && lane < TILE_CELLS * TILE_CELLS {
        // Each of the first 25 lanes writes the sums of one cell the tile overlaps, at the tile's slot for that cell.
        let last_pixel = min(tile_origin + vec2<u32>(TILE - 1u), size - vec2<u32>(1u));
        let last_cell = last_pixel * AMBIENT_CELLS / size;
        let cell = first_cell + vec2<u32>(lane % TILE_CELLS, lane / TILE_CELLS);
        if cell.x <= last_cell.x && cell.y <= last_cell.y {
            let tile = group.y * u.stats.z + group.x;
            let slot = min(tile * TILE_CELLS * TILE_CELLS + lane, arrayLength(&partials) - 1u);
            let base = lane * 4u;
            partials[slot] = vec4<u32>(
                atomicLoad(&tile_cells[base]),
                atomicLoad(&tile_cells[base + 1u]),
                atomicLoad(&tile_cells[base + 2u]),
                atomicLoad(&tile_cells[base + 3u]),
            );
        }
    }
}
