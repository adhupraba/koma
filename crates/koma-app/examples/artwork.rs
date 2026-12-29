//! Times what the UI thread does in the artwork service with a full cache of list rows (step 11, pull request 6b),
//! without a GPU: `cargo run --release -p koma-app --example artwork`. Run it on an otherwise idle machine.
//!
//! The cache is filled with rows of 64 x 96 px, 24.6 KB each (`Row` at scale 1.33), about 10,900 of them. Then a list
//! of 64 rows scrolls through rows that were never seen, so that every new picture evicts an old one:
//!
//! - by a screen: 64 new rows each time, which take four frames of 16;
//! - by a quarter: 16 new rows and 48 that are on the GPU already, in one frame.
//!
//! `want` and each `before_frame` that hands over a full frame are timed. A load takes no time here and upload, retire and
//! the wake do nothing, so **uploading is not in these times**, nor the size of what the program keeps for a picture.
//! What a page wants is marked as used when it asks, so the pictures that a frame evicts are never preceded by wanted
//! ones in the order of use; `koma-artwork`'s example times that case for the cache alone.

// A developer benchmark reports on the terminal.
#![allow(clippy::print_stdout)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use koma_app::artwork::{Artwork, Loaded};
use koma_artwork::{FRAME_PICTURES, PictureId, SizeBucket, TEXTURE_BYTES, Wanted, target_pixels};
use koma_core::ItemId;

/// The rows that a list shows.
const SCREEN: usize = 64;
/// How often the list scrolls in each case.
const STEPS: usize = 2000;
/// How long the loads of one step may take before the run is given up.
const LIMIT: Duration = Duration::from_secs(10);

struct Run {
    service: Artwork<(), ()>,
    /// How many loads have begun.
    loads: Arc<AtomicUsize>,
    want_ms: Vec<f64>,
    frame_ms: Vec<f64>,
}

impl Run {
    fn new(bytes: u64) -> anyhow::Result<Self> {
        let loads = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&loads);
        let service = Artwork::start(
            move |_, _| {
                count.fetch_add(1, Ordering::Release);
                Loaded::Ready { staged: (), bytes }
            },
            || {},
            |_| {},
        )
        .context("cannot start the service")?;
        Ok(Self {
            service,
            loads,
            want_ms: Vec::new(),
            frame_ms: Vec::new(),
        })
    }

    /// Asks for the list and draws frames until its `new` pictures are there.
    fn show(&mut self, list: &[Wanted], new: usize) -> anyhow::Result<()> {
        let began = Instant::now();
        let target = self.loads.load(Ordering::Acquire) + new;
        let list = list.to_vec();
        let start = Instant::now();
        self.service.want(1, list);
        self.want_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        while self.loads.load(Ordering::Acquire) < target {
            ensure!(began.elapsed() < LIMIT, "the loads do not end");
            thread::yield_now();
        }
        // The last load has begun; give it the moment to hand its result over.
        thread::sleep(Duration::from_millis(1));
        let mut arrived = 0;
        while arrived < new {
            ensure!(began.elapsed() < LIMIT, "the pictures do not arrive");
            let start = Instant::now();
            let pictures = self
                .service
                .before_frame(|staged| staged.into_iter().map(Some).collect(), drop);
            let took = start.elapsed().as_secs_f64() * 1000.0;
            arrived += pictures.len();
            if pictures.len() == FRAME_PICTURES {
                self.frame_ms.push(took);
            }
        }
        Ok(())
    }
}

fn print(label: &str, samples: &mut [f64]) {
    samples.sort_unstable_by(f64::total_cmp);
    let at = |hundredths: usize| {
        let index = (samples.len() * hundredths / 100).min(samples.len().saturating_sub(1));
        samples.get(index).copied().unwrap_or_default()
    };
    println!(
        "  {label}: median {:.3} ms, p99 {:.3} ms, maximum {:.3} ms of {}",
        at(50),
        at(99),
        at(100),
        samples.len()
    );
}

fn main() -> anyhow::Result<()> {
    let (width, height) = target_pixels(SizeBucket::Row, 1.33);
    let bytes = u64::from(width) * u64::from(height) * 4;
    let full = usize::try_from(TEXTURE_BYTES / bytes)?.next_multiple_of(SCREEN);
    for (case, new) in [("a screen", SCREEN), ("a quarter", SCREEN / 4)] {
        let rows = full + SCREEN + STEPS * new;
        let list: Vec<Wanted> = (0..rows)
            .zip(0..)
            .map(|(row, item)| Wanted {
                // As long as the name of a file of the store.
                id: PictureId::new(format!("{row:064}").into(), SizeBucket::Row, 1.33),
                item: ItemId(item),
            })
            .collect();
        let mut run = Run::new(bytes)?;
        for screen in list[..full].chunks(SCREEN) {
            run.show(screen, SCREEN)?;
        }
        // The first screen of the scrolling, not timed with the rest.
        run.show(&list[full..full + SCREEN], SCREEN)?;
        run.want_ms.clear();
        run.frame_ms.clear();
        for step in 1..=STEPS {
            let from = full + step * new;
            run.show(&list[from..from + SCREEN], new)?;
        }
        println!("Scrolling by {case} into a cache of {full} rows:");
        print("want", &mut run.want_ms);
        print("before_frame", &mut run.frame_ms);
    }
    Ok(())
}
