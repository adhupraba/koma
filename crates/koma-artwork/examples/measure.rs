//! Measures what the artwork service costs away from the GPU (step 11, pull request 6): decoding a picture into each
//! box, and adding a frame's pictures to a full cache. Run it on an otherwise idle machine, in release:
//!
//! - `cargo run --release -p koma-artwork --example measure -- make <folder>` writes the test pictures, all of noise,
//!   which is hard to decode. The progressive JPEG files need `python3` with Pillow, because `image` writes none.
//! - `... -- decode <folder>` times every picture of that folder into every box at the scales 1, 1.33 and 2, on one
//!   thread and on two at once, and reports the process's peak memory for each picture (Linux).
//! - `... -- cache` times [`PictureCache::add`] of one frame of list rows into a full cache.
//!
//! The pictures are written by a run of their own, so that making them is not in the peak memory.

// A developer benchmark reports on the terminal.
#![allow(clippy::print_stdout)]

use std::collections::HashSet;
use std::error::Error;
use std::fs;
use std::hint::black_box;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageFormat, RgbImage, RgbaImage};
use koma_artwork::{
    FRAME_PICTURES, PictureCache, PictureId, SizeBucket, TEXTURE_BYTES, decode_to, target_pixels,
};

/// Decodes of each picture into each box, on each thread.
const RUNS: usize = 10;
/// Timed calls of `add`.
const ADDS: usize = 2000;
/// The quality of the JPEG test pictures.
const QUALITY: u8 = 90;

const BUCKETS: [SizeBucket; 9] = [
    SizeBucket::Row,
    SizeBucket::Candidate,
    SizeBucket::Profile,
    SizeBucket::UpNext,
    SizeBucket::Shelf,
    SizeBucket::Grid,
    SizeBucket::Still,
    SizeBucket::OneSheet,
    SizeBucket::Backdrop,
];
const SCALES: [f32; 3] = [1.0, 1.33, 2.0];

/// Bytes without a pattern, the same in every run (xorshift64).
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    std::iter::repeat_with(|| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state.to_le_bytes()
    })
    .flatten()
    .take(length)
    .collect()
}

fn jpeg(folder: &Path, name: &str, width: u32, height: u32) -> Result<(), Box<dyn Error>> {
    let pixels = RgbImage::from_raw(width, height, noise(width as usize * height as usize * 3))
        .ok_or("the noise has the wrong length")?;
    let mut bytes = Vec::new();
    pixels.write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, QUALITY))?;
    let baseline = folder.join(format!("{name}-{width}x{height}.jpg"));
    fs::write(&baseline, bytes)?;
    let progressive = folder.join(format!("{name}-{width}x{height}-progressive.jpg"));
    let script = "import sys; from PIL import Image; \
                  Image.open(sys.argv[1]).save(sys.argv[2], 'JPEG', quality=90, progressive=True)";
    let status = Command::new("python3")
        .args(["-I", "-c", script])
        .args([&baseline, &progressive])
        .status()?;
    if !status.success() {
        return Err("python3 with Pillow is needed for the progressive JPEG".into());
    }
    Ok(())
}

fn png(folder: &Path, name: &str, width: u32, height: u32) -> Result<(), Box<dyn Error>> {
    let pixels = RgbaImage::from_raw(width, height, noise(width as usize * height as usize * 4))
        .ok_or("the noise has the wrong length")?;
    let mut bytes = Cursor::new(Vec::new());
    pixels.write_to(&mut bytes, ImageFormat::Png)?;
    fs::write(
        folder.join(format!("{name}-{width}x{height}.png")),
        bytes.into_inner(),
    )?;
    Ok(())
}

/// A poster and a backdrop as the providers send them, and the largest picture the decoder accepts (32 MiB as RGBA).
fn make(folder: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(folder)?;
    jpeg(folder, "poster", 780, 1170)?;
    jpeg(folder, "backdrop", 1920, 1080)?;
    png(folder, "backdrop", 1920, 1080)?;
    jpeg(folder, "largest", 4096, 2048)?;
    png(folder, "largest", 4096, 2048)?;
    println!("wrote the test pictures");
    Ok(())
}

/// The value at `share` of the sorted times.
fn at(sorted: &[f64], share: usize) -> f64 {
    sorted[(sorted.len() - 1) * share / 100]
}

/// The most memory this process had resident since the last reset, in MiB, where the system tells it (Linux).
fn peak_mib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib / 1024)
}

/// Times [`RUNS`] decodes on each of `threads` threads that start together, sorted.
fn time_decodes(
    bytes: &[u8],
    size: (u32, u32),
    threads: usize,
) -> Result<Vec<f64>, Box<dyn Error>> {
    let start = Barrier::new(threads);
    let mut times = thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    start.wait();
                    (0..RUNS)
                        .map(|_| {
                            let t0 = Instant::now();
                            let picture = decode_to(black_box(bytes), size)?;
                            let ms = t0.elapsed().as_secs_f64() * 1000.0;
                            black_box(picture);
                            Ok(ms)
                        })
                        .collect::<Result<Vec<f64>, koma_artwork::ArtworkError>>()
                })
            })
            .collect();
        let mut times = Vec::new();
        for worker in workers {
            times.extend(worker.join().map_err(|_| "a decoding thread panicked")??);
        }
        Ok::<_, Box<dyn Error>>(times)
    })?;
    times.sort_by(f64::total_cmp);
    Ok(times)
}

fn decode(folder: &Path) -> Result<(), Box<dyn Error>> {
    let mut files: Vec<PathBuf> = fs::read_dir(folder)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    files.sort();
    let (mut worst, mut worst_of) = (0.0_f64, String::new());
    for file in &files {
        let name = file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let bytes = fs::read(file)?;
        if let Err(error) = decode_to(&bytes, (1, 1)) {
            println!("\n=== {name}: refused, {error} ===");
            continue;
        }
        for threads in [1, 2] {
            // Sets the peak back to what is resident now. It does nothing where there is no such file.
            let reset = fs::write("/proc/self/clear_refs", "5").is_ok();
            println!(
                "\n=== {name} ({} KiB), {threads} thread(s), {RUNS} runs each ===",
                bytes.len() / 1024
            );
            for scale in SCALES {
                for bucket in BUCKETS {
                    let size = target_pixels(bucket, scale);
                    let times = time_decodes(&bytes, size, threads)?;
                    let (median, max) = (at(&times, 50), at(&times, 100));
                    println!(
                        "  {bucket:?} at {scale}: {} x {}: median {median:.1} ms, max {max:.1} ms",
                        size.0, size.1
                    );
                    if max > worst {
                        worst = max;
                        worst_of = format!("{name}, {bucket:?} at {scale}, {threads} thread(s)");
                    }
                }
            }
            match peak_mib().filter(|_| reset) {
                Some(peak) => println!("  peak memory of the process: {peak} MiB"),
                None => println!("  peak memory: not measured on this system"),
            }
        }
    }
    println!("\nlongest: {worst:.1} ms ({worst_of}); the shutdown waits 500 ms");
    Ok(())
}

/// A list row whose key is as long as a key of the store.
fn row(number: usize) -> PictureId {
    PictureId::new(Arc::from(format!("{number:064x}")), SizeBucket::Row, 1.33)
}

fn cache() {
    let (width, height) = target_pixels(SizeBucket::Row, 1.33);
    let bytes = u64::from(width) * u64::from(height) * 4;
    let full = usize::try_from(TEXTURE_BYTES / bytes).unwrap_or_default();
    for (case, kept) in [("nothing kept", 0), ("the oldest kept", FRAME_PICTURES)] {
        let mut cache = PictureCache::new(TEXTURE_BYTES);
        let rows: Vec<_> = (0..full).map(|n| (row(n), n, bytes)).collect();
        let filled = cache.add(rows, &HashSet::new());
        let mut times = Vec::with_capacity(ADDS);
        let mut next = full;
        for _ in 0..ADDS {
            let new: Vec<_> = (next..next + FRAME_PICTURES)
                .map(|n| (row(n), n, bytes))
                .collect();
            next += FRAME_PICTURES;
            // The wanted set: what was wanted before, and the new ones.
            let keep: HashSet<PictureId> = (0..kept)
                .map(row)
                .chain(new.iter().map(|(id, _, _)| id.clone()))
                .collect();
            let t0 = Instant::now();
            let added = cache.add(black_box(new), &keep);
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            black_box(added);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "add {FRAME_PICTURES} rows of {width} x {height} into {full} ({case}, {} refused while filling): \
             median {:.3} ms, p99 {:.3} ms, max {:.3} ms",
            filled.refused.len(),
            at(&times, 50),
            at(&times, 99),
            at(&times, 100)
        );
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["make", folder] => make(Path::new(folder)),
        ["decode", folder] => decode(Path::new(folder)),
        ["cache"] => {
            cache();
            Ok(())
        }
        _ => Err("usage: measure make <folder> | decode <folder> | cache".into()),
    }
}
