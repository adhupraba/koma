//! Feeds UTF-8 fuzz inputs into a reused libass `Session` via `load_script` and renders at fixed
//! and input-derived timestamps. A crash here becomes a regression test in `koma-subs`
//! (docs/testing/strategy.md).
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

fuzz_target!(|data: &[u8]| {
    let Ok(script) = std::str::from_utf8(data) else {
        return;
    };
    SESSION.with(|cell| {
        let mut slot = cell.borrow_mut();
        let session = match slot.as_mut() {
            Some(existing) => existing,
            None => match Session::new(CONFIG, None) {
                Ok(created) => slot.insert(created),
                Err(_) => return,
            },
        };
        let _ = session.load_script(script);
        for time_ms in [0_i64, 1_000, 10_000]
            .into_iter()
            .chain(derived_times(data))
        {
            let frame = session.render(time_ms);
            black_box(frame.images().count());
        }
    });
});
