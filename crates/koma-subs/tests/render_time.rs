//! Manual render-time measurement of one subtitle picture: libass with a heavily typeset script, and
//! bitmap composition into a 4K canvas. The figures are recorded in `docs/testing/performance.md`.
//!
//! Run in release on an idle machine:
//! `cargo test --release -p koma-subs --test render_time -- --ignored --nocapture --test-threads=1`.

use std::fmt::Write as _;
use std::time::Instant;

use koma_subs::bitmap::BitmapImage;
use koma_subs::fonts::BUNDLED_FONTS;
use koma_subs::{Margins, Rect, RendererConfig, Session, SubtitleCanvas, VideoColour, VideoMatrix};

/// Pictures per case: ten seconds of 24 fps.
const FRAMES: u32 = 240;
const EVENTS: u32 = 20;
const VIDEO: VideoColour = VideoColour {
    matrix: VideoMatrix::Bt709,
    full_range: false,
};

/// Prints mean, 95th percentile (nearest rank) and maximum of `times` in milliseconds.
#[allow(clippy::print_stdout)] // ignored manual benchmark prints its figures for --nocapture
fn report(case: &str, mut times: Vec<f64>) {
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / f64::from(FRAMES);
    let p95 = times[(times.len() * 95).div_ceil(100) - 1];
    let max = times[times.len() - 1];
    println!(
        "{case}: mean {mean:.2} ms, p95 {p95:.2} ms, max {max:.2} ms ({} frames)",
        times.len()
    );
}

/// Twenty events on screen at once, each placed, blurred, turning and with karaoke.
#[allow(clippy::unwrap_used)] // test helper: writing to a `String` cannot fail
fn typeset_script() -> String {
    let mut script = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Instrument Sans,56,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,4,2,5,10,10,10,1\n\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for event in 0..EVENTS {
        let x = 240 + (event % 4) * 480;
        let y = 108 + (event / 4) * 216;
        writeln!(
            script,
            "Dialogue: {event},0:00:00.00,0:00:10.00,Default,,0,0,0,,{{\\pos({x},{y})\\blur2\\t(\\frz360)}}\
{{\\k100}}Sample {{\\k200}}karaoke {{\\k300}}line {{\\k400}}{event}"
        )
        .unwrap();
    }
    script
}

#[test]
#[ignore = "manual render-time measurement"]
fn typeset_render_time() {
    let config = RendererConfig {
        width: 1920,
        height: 1080,
        storage_width: 1920,
        storage_height: 1080,
        margins: Margins::default(),
    };
    let mut session = Session::new(config, Some(&typeset_script())).unwrap();
    for font in &BUNDLED_FONTS {
        session.add_font(font.name, font.bytes).unwrap();
    }
    let mut canvas = SubtitleCanvas::new(1920, 1080).unwrap();
    let times = (0..FRAMES)
        .map(|picture| {
            let start = Instant::now();
            let frame = session.render(i64::from(picture) * 1000 / 24);
            canvas.compose(frame.images(), frame.matrix(), VIDEO);
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            assert!(canvas.dirty().is_some(), "picture {picture} is empty");
            elapsed
        })
        .collect();
    report("typeset 1920x1080", times);
}

/// A rectangle of noise at (`x`, `y`): every pixel another of 255 colours with its own alpha, none
/// transparent. `seed` gives another picture.
#[allow(clippy::unwrap_used)] // test helper: the sizes used here are within the bitmap limit
fn noise(x: u32, y: u32, width: u32, height: u32, seed: u32) -> BitmapImage {
    let palette: Vec<u32> = (0..256_u32)
        .map(|entry| (entry.max(1) << 24) | (entry.wrapping_mul(0x9E37_79B9) & 0x00FF_FFFF))
        .collect();
    let mut state = seed;
    let indices: Vec<u8> = (0..width * height)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state.to_be_bytes()[0].max(1)
        })
        .collect();
    BitmapImage::from_indexed(x, y, width, height, width as usize, &indices, &palette).unwrap()
}

#[test]
#[ignore = "manual render-time measurement"]
fn bitmap_render_time() {
    let video = Rect {
        x: 0,
        y: 0,
        width: 3840,
        height: 2160,
    };
    let mut canvas = SubtitleCanvas::new(video.width, video.height).unwrap();
    for (case, x, y, width, height) in [
        ("bitmap caption 1200x140 to 3840x2160", 360, 900, 1200, 140),
        (
            "bitmap full frame noise 1920x1080 to 3840x2160",
            0,
            0,
            1920,
            1080,
        ),
    ] {
        // Two pictures taken in turn, so that the content changes every frame. Making them is not timed.
        let images = [
            [noise(x, y, width, height, 1)],
            [noise(x, y, width, height, 2)],
        ];
        let times = images
            .iter()
            .cycle()
            .take(FRAMES as usize)
            .map(|picture| {
                let start = Instant::now();
                canvas.compose_bitmaps(picture, (1920, 1080), video);
                let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                assert!(canvas.dirty().is_some());
                elapsed
            })
            .collect();
        report(case, times);
    }
}
