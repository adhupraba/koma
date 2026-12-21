//! Feeds a Matroska-style `codec_private` header and up to four event chunks into a reused libass
//! `Session` and renders at fixed and input-derived timestamps. A crash here becomes a regression
//! test in `koma-subs` (docs/testing/strategy.md).
#![no_main]

use std::cell::RefCell;
use std::hint::black_box;

use koma_subs::{Margins, RendererConfig, Session};
use libfuzzer_sys::fuzz_target;

const CONFIG: RendererConfig = RendererConfig {
    width: 320,
    height: 180,
    storage_width: 320,
    storage_height: 180,
    margins: Margins {
        top: 0,
        bottom: 0,
        left: 0,
        right: 0,
    },
};

const MINIMAL_ASS_HEADER: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 180\n\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Instrument Sans,24,&H00FFFFFF,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,10,10,10,1\n\n\
[Events]\n\
Format: ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
}

fn derived_times(data: &[u8]) -> [i64; 3] {
    let mut times = [0_i64; 3];
    for (index, slot) in times.iter_mut().enumerate() {
        let start = index * 2;
        if let Some(pair) = data.get(start..start + 2) {
            let value = u16::from_le_bytes([pair[0], pair[1]]);
            *slot = i64::from(value % 60_000);
        }
    }
    times
}

fn split_input(data: &[u8]) -> (&[u8], Vec<&[u8]>) {
    if let Some(nul) = data.iter().position(|&byte| byte == 0) {
        let prefix = &data[..nul];
        let chunks = data[nul + 1..]
            .split(|&byte| byte == 0)
            .take(4)
            .collect();
        return (prefix, chunks);
    }
    let chunk_size = (data.len() / 4).max(1);
    let slices: Vec<&[u8]> = data.chunks(chunk_size).take(4).collect();
    if slices.len() > 1 {
        (slices[0], slices[1..].to_vec())
    } else {
        (slices.first().copied().unwrap_or(&[]), slices)
    }
}

fuzz_target!(|data: &[u8]| {
    SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        let session = match slot.as_mut() {
            Some(existing) => existing,
            None => match Session::new(CONFIG, None) {
                Ok(created) => slot.insert(created),
                Err(_) => return,
            },
        };
        let _ = session.load_script(MINIMAL_ASS_HEADER);
        let (prefix, chunks) = split_input(data);
        let _ = session.codec_private(prefix);
        for (index, chunk) in chunks.into_iter().enumerate() {
            let start_ms = i64::try_from(index).unwrap_or(0) * 1_000;
            let _ = session.chunk(chunk, start_ms, 1_000);
        }
        for time_ms in [0_i64, 1_000, 10_000]
            .into_iter()
            .chain(derived_times(data))
        {
            let frame = session.render(time_ms);
            black_box(frame.images().count());
        }
    });
});
