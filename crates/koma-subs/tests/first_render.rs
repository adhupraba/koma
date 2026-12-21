//! Manual fontconfig cold-start measurement for libass first render.
//!
//! [Verify] V-103: fontconfig first-cache startup cost on fresh Linux. Run once after removing
//! only the configured `<cachedir>`, then once warm, with `FONTCONFIG_FILE` pointing at a minimal
//! config containing system font directories and one empty `<cachedir>`.

use std::time::Instant;

use koma_subs::{Margins, RendererConfig, Session};

const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 384\nPlayResY: 288\n\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Instrument Sans,32,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello\n";

#[test]
#[ignore = "manual fontconfig cold-start measurement"]
#[allow(clippy::print_stdout)] // ignored manual benchmark prints elapsed ms for --nocapture
fn first_render_time() {
    let config = RendererConfig {
        width: 384,
        height: 288,
        storage_width: 384,
        storage_height: 288,
        margins: Margins::default(),
    };
    let start = Instant::now();
    let mut session = Session::new(config, Some(SCRIPT)).unwrap();
    let frame = session.render(0);
    let count = frame.images().count();
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("first_render: {elapsed_ms:.2} ms ({count} images)");
    assert!(count > 0);
}
