// The ambient sum pass (step 5 design, section 7.5): one invocation per cell of the 48 x 24 ambient copy adds the
// convert pass's partial sums of the tiles that overlap the cell, or, for crops too small for those (below 768 x 384),
// reads the converted picture itself, and writes the cell's average into the copy. A cell with no pixel of its own
// (crops below 48 x 24) takes the pixel at its centre. The f64 reference is `testing::reference_ambient`.

struct SumUniforms {
    // [width, height, tiles_x, direct] of the converted picture.
    size_tiles_direct: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: SumUniforms;
@group(0) @binding(1) var<storage, read> partials: array<vec4<u32>>;
@group(0) @binding(2) var converted: texture_2d<f32>;
@group(0) @binding(3) var ambient: texture_storage_2d<rgba16float, write>;

const CELLS: vec2<u32> = vec2<u32>(48u, 24u);
const TILE: u32 = 64u;
const TILE_CELLS: u32 = 5u;
const FIXED_POINT_SCALE: f32 = 65536.0;
// Loop bounds, so no loop can run away whatever the uniforms say: a cell of a picture up to 16384 pixels on a side
// spans at most 12 tiles and, on the direct path (one side below 768 or 384 pixels), at most 683 pixels per side.
const MAX_TILES: u32 = 16u;
const MAX_SPAN: u32 = 1024u;

fn fixed_point(light: f32) -> u32 {
    return u32(clamp(light, 0.0, 1.0) * FIXED_POINT_SCALE + 0.5);
}

// The first pixel of each cell: the smallest x with x * 48 / width >= cell (and the same down).
fn cell_start(cell: vec2<u32>, size: vec2<u32>) -> vec2<u32> {
    return (cell * size + CELLS - vec2<u32>(1u)) / CELLS;
}

@compute @workgroup_size(8, 8)
fn cs_main(@builtin(global_invocation_id) id: vec3<u32>) {
    let cell = id.xy;
    if cell.x >= CELLS.x || cell.y >= CELLS.y {
        return;
    }
    let size = u.size_tiles_direct.xy;
    let start = cell_start(cell, size);
    let end = cell_start(cell + vec2<u32>(1u), size);
    if end.x <= start.x || end.y <= start.y {
        let centre = (2u * cell + vec2<u32>(1u)) * size / (2u * CELLS);
        let light = textureLoad(converted, min(centre, size - vec2<u32>(1u)), 0).rgb;
        textureStore(ambient, cell, vec4<f32>(light, 1.0));
        return;
    }
    // Light is summed in fixed point, split into whole units (hi) and 2^-16 steps (lo) so no u32 overflows.
    var hi = vec3<u32>(0u);
    var lo = vec3<u32>(0u);
    var count = 0u;
    if u.size_tiles_direct.w == 1u {
        let last = min(end, start + vec2<u32>(MAX_SPAN));
        for (var y = start.y; y < last.y; y++) {
            for (var x = start.x; x < last.x; x++) {
                let rgb = textureLoad(converted, vec2<u32>(x, y), 0).rgb;
                let p = vec3<u32>(fixed_point(rgb.r), fixed_point(rgb.g), fixed_point(rgb.b));
                hi += p >> vec3<u32>(16u);
                lo += p & vec3<u32>(0xFFFFu);
                count += 1u;
            }
        }
    } else {
        let first_tile = start / TILE;
        let last_tile = min((end - vec2<u32>(1u)) / TILE, first_tile + vec2<u32>(MAX_TILES - 1u));
        let last_slot = arrayLength(&partials) - 1u;
        for (var ty = first_tile.y; ty <= last_tile.y; ty++) {
            for (var tx = first_tile.x; tx <= last_tile.x; tx++) {
                // The tile's first cell, as the convert pass numbered the cells it overlaps.
                let tile_cell = vec2<u32>(tx, ty) * TILE * CELLS / size;
                let local = min(cell - tile_cell, vec2<u32>(TILE_CELLS - 1u));
                let tile = ty * u.size_tiles_direct.z + tx;
                let slot = min(tile * TILE_CELLS * TILE_CELLS + local.y * TILE_CELLS + local.x, last_slot);
                let p = partials[slot];
                hi += p.xyz >> vec3<u32>(16u);
                lo += p.xyz & vec3<u32>(0xFFFFu);
                count += p.w;
            }
        }
    }
    let sum = vec3<f32>(hi) + vec3<f32>(lo) / FIXED_POINT_SCALE;
    textureStore(ambient, cell, vec4<f32>(sum / f32(max(count, 1u)), 1.0));
}
