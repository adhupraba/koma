//! The artwork service with a real store, real files and the real load, without a GPU: the decoded picture stands for
//! the upload memory and for the texture.
// Test code outside `#[test]` functions too: a failed unwrap or expect is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::io::Cursor;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use image::{ImageBuffer, ImageFormat, Rgba};
use koma_app::artwork::{Artwork, load_picture};
use koma_artwork::{DecodedImage, PictureId, SizeBucket, Wanted};
use koma_core::ItemId;
use koma_net::DiskCache;

/// How long the test waits for what has to happen.
const LIMIT: Duration = Duration::from_secs(10);

const BUCKETS: [SizeBucket; 3] = [SizeBucket::Row, SizeBucket::Shelf, SizeBucket::Grid];
const PICTURES: u8 = 60;
/// The picture without a file and the one whose file is no picture.
const GONE: u8 = 25;
const BROKEN: u8 = 33;

/// The colours of the four corners of picture `n`: every corner and every picture has its own.
fn corners(n: u8) -> [[u8; 4]; 4] {
    [
        [200, n, 10, 255],
        [10, 200, n, 255],
        [n, 10, 200, 255],
        [200, 200, n, 255],
    ]
}

/// A PNG of twice the box, in four quarters of one colour each.
fn png(n: u8, (width, height): (u32, u32)) -> Vec<u8> {
    let (width, height) = (width * 2, height * 2);
    let picture = ImageBuffer::from_fn(width, height, |x, y| {
        let corner = usize::from(x >= width / 2) + 2 * usize::from(y >= height / 2);
        Rgba(corners(n)[corner])
    });
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The pictures at the corners, in the order of [`corners`].
fn corner_pixels(picture: &DecodedImage) -> [[u8; 4]; 4] {
    let (right, bottom) = (picture.width - 1, picture.height - 1);
    [(0, 0), (right, 0), (0, bottom), (right, bottom)].map(|(x, y)| {
        let at = ((y * picture.width + x) * 4) as usize;
        picture.rgba[at..at + 4].try_into().unwrap()
    })
}

/// Stores the pictures and gives what a page would want of them.
fn library(store: &DiskCache) -> Vec<Wanted> {
    (0..PICTURES)
        .map(|n| {
            let bucket = BUCKETS[usize::from(n) % BUCKETS.len()];
            let put = |bytes: &[u8]| {
                store
                    .put_content(bytes, Duration::from_hours(1), SystemTime::now())
                    .unwrap()
            };
            let key = match n {
                GONE => DiskCache::name_of("gone"),
                BROKEN => put(b"not a picture"),
                n => {
                    let id = PictureId::new("".into(), bucket, 1.0);
                    put(&png(n, id.size()))
                }
            };
            Wanted {
                id: PictureId::new(key.into(), bucket, 1.0),
                item: ItemId(i64::from(n)),
            }
        })
        .collect()
}

fn arrived(missed: &Receiver<ItemId>) -> i64 {
    missed.recv_timeout(LIMIT).expect("a missing item").0
}

#[test]
fn scrolled_pages_end_with_the_last_list() {
    let dir = tempfile::tempdir().unwrap();
    let store = DiskCache::open(dir.path(), 64 * 1024 * 1024).unwrap();
    let list = library(&store);

    // No load ends before the test opens the gate.
    let gate = Arc::new(Mutex::new(()));
    let closed = gate.lock().unwrap();
    let (wake, wakes) = mpsc::channel();
    let (missing, missed) = mpsc::channel();
    let mut service: Artwork<DecodedImage, DecodedImage> = Artwork::start(
        {
            let gate = Arc::clone(&gate);
            move |wanted, interrupt| {
                drop(gate.lock().unwrap_or_else(PoisonError::into_inner));
                load_picture(&store, wanted, SystemTime::now(), interrupt, |picture| {
                    Some(picture.clone())
                })
            }
        },
        move || {
            let _ = wake.send(());
        },
        move |item| {
            let _ = missing.send(item);
        },
    )
    .unwrap();

    // Scrolled twice before anything is ready.
    for first in [0, 10, 20] {
        let end = (first + 40).min(list.len());
        service.want(1, list[first..end].to_vec());
    }
    drop(closed);

    // The last list without the two that have no picture.
    let expected = list.len() - 20 - 2;
    let mut shown = HashSet::new();
    while shown.len() < expected {
        wakes.recv_timeout(LIMIT).expect("a wake");
        let pictures = service.before_frame(
            |staged| staged.into_iter().map(Some).collect(),
            |_| unreachable!("nothing leaves"),
        );
        shown.extend(pictures);
    }
    let mut reported = [arrived(&missed), arrived(&missed)];
    reported.sort_unstable();
    assert_eq!(reported, [i64::from(GONE), i64::from(BROKEN)]);

    for (n, wanted) in (0..PICTURES).zip(&list) {
        let picture = service.picture(&wanted.id);
        if n < 20 || n == GONE || n == BROKEN {
            assert!(picture.is_none(), "{n}");
        } else {
            let picture = picture.unwrap_or_else(|| panic!("{n} is not there"));
            assert_eq!((picture.width, picture.height), wanted.id.size(), "{n}");
            assert_eq!(corner_pixels(picture), corners(n), "{n}");
        }
    }

    service.stop();
    assert!(service.join_within(LIMIT), "both threads end");
    assert_eq!(missed.try_recv(), Err(TryRecvError::Empty), "only the two");
}
