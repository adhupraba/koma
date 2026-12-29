use std::cell::Cell;
use std::io::Cursor;
use std::time::{Duration, UNIX_EPOCH};

use image::{ImageBuffer, ImageFormat, Rgba};
use koma_artwork::{PictureId, SizeBucket};
use koma_core::ItemId;
use tempfile::TempDir;

use super::*;

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = ImageBuffer::from_pixel(width, height, Rgba([200u8, 10, 20, 255]));
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The time at which the pictures of a test are stored.
fn stored_at() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

struct Store {
    dir: TempDir,
    cache: DiskCache,
}

impl Store {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        Self { dir, cache }
    }

    /// Stores the bytes for an hour and gives the picture of them in a list row.
    fn put(&self, bytes: &[u8]) -> Wanted {
        let name = self
            .cache
            .put_content(bytes, Duration::from_hours(1), stored_at())
            .unwrap();
        row(&name)
    }

    /// When the file was last written or read, which the store sets at each read.
    fn used(&self, wanted: &Wanted) -> SystemTime {
        let file = self.dir.path().join(format!("{}.cache", wanted.id.key()));
        std::fs::metadata(file).unwrap().modified().unwrap()
    }
}

/// A poster of a list row, 48 x 72 px.
fn row(key: &str) -> Wanted {
    Wanted {
        id: PictureId::new(key.into(), SizeBucket::Row, 1.0),
        item: ItemId(1),
    }
}

/// Upload memory that keeps the size it was given.
#[allow(clippy::unnecessary_wraps)] // the shape that `load_picture` asks for
fn keep_size(picture: &DecodedImage) -> Option<(u32, u32)> {
    Some((picture.width, picture.height))
}

fn load(store: &Store, wanted: &Wanted) -> Loaded<(u32, u32)> {
    load_picture(
        &store.cache,
        wanted,
        stored_at(),
        &Interrupt::new(),
        keep_size,
    )
}

#[test]
fn a_stored_picture_is_ready() {
    let store = Store::new();
    // Wider than the box, so cropped and scaled down to it.
    let cropped = store.put(&png(200, 100));
    assert_eq!(
        load(&store, &cropped),
        Loaded::Ready {
            staged: (48, 72),
            bytes: 48 * 72 * 4
        }
    );
    // Smaller than the box, so only cropped to its shape.
    let small = store.put(&png(20, 20));
    assert_eq!(
        load(&store, &small),
        Loaded::Ready {
            staged: (13, 20),
            bytes: 13 * 20 * 4
        }
    );
}

#[test]
fn no_file_is_missing() {
    let store = Store::new();
    let wanted = row(&DiskCache::name_of("nothing"));
    assert_eq!(load(&store, &wanted), Loaded::Missing);
}

#[test]
fn an_expired_file_is_missing() {
    let store = Store::new();
    let wanted = store.put(&png(48, 72));
    let later = stored_at() + Duration::from_hours(2);
    let loaded = load_picture(&store.cache, &wanted, later, &Interrupt::new(), keep_size);
    assert_eq!(loaded, Loaded::Missing);
}

#[test]
fn a_broken_file_is_missing() {
    let store = Store::new();
    let wanted = store.put(b"not a picture");
    assert_eq!(load(&store, &wanted), Loaded::Missing);
}

#[test]
fn a_failed_upload_is_not_missing() {
    let store = Store::new();
    let wanted = store.put(&png(48, 72));
    let loaded: Loaded<()> = load_picture(
        &store.cache,
        &wanted,
        stored_at(),
        &Interrupt::new(),
        |_| None,
    );
    assert_eq!(loaded, Loaded::Failed);
}

#[test]
fn an_interrupt_stops_between_the_steps() {
    let store = Store::new();
    let picture = store.put(&png(200, 100));
    let broken = store.put(b"not a picture");
    let later = stored_at() + Duration::from_secs(100);

    // Before the start: the file is not read.
    let interrupt = Interrupt::new();
    interrupt.trigger();
    let loaded: Loaded<()> = load_picture(&store.cache, &picture, later, &interrupt, |_| {
        unreachable!("interrupted")
    });
    assert_eq!(loaded, Loaded::Failed);
    assert_eq!(store.used(&picture), stored_at());

    // The interrupt comes before the n-th question: nothing is done after it, and nothing is asked any more.
    let stop_at = |wanted: &Wanted, n: u32| {
        let asked = Cell::new(0);
        let staged = Cell::new(false);
        let loaded = load_until(
            &store.cache,
            wanted,
            later,
            &|| {
                asked.set(asked.get() + 1);
                asked.get() == n
            },
            |_| {
                staged.set(true);
                Some(())
            },
        );
        (loaded, asked.get(), staged.get())
    };
    // Before reading, before decoding, before scaling and before staging.
    for n in 1..=4 {
        assert_eq!(stop_at(&picture, n), (Loaded::Failed, n, false), "{n}");
    }
    // Read, but not decoded: a broken file is not found out.
    assert_eq!(stop_at(&broken, 2), (Loaded::Failed, 2, false));
    // Decoded before the third question.
    assert_eq!(stop_at(&broken, 3), (Loaded::Missing, 2, false));
}
