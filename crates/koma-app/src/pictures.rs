//! Which pictures each page wants, as the pages ask (their requests) and as the artwork service asks (ids at the scale
//! of the window).
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use koma_artwork::{PictureId, SizeBucket, Wanted};
use koma_ui::data::{PictureRequest, PictureSize};
use koma_ui::focus::Scope;

/// The pictures the pages want, by page, at the scale of the window.
pub struct Wants {
    scale: f32,
    pages: BTreeMap<u64, Vec<PictureRequest>>,
}

impl Default for Wants {
    fn default() -> Self {
        Self::new()
    }
}

impl Wants {
    /// No page wants anything yet, at scale 1.0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            scale: 1.0,
            pages: BTreeMap::new(),
        }
    }

    /// Takes the scale of the window and says whether it is a new one. A value that is not positive and finite is
    /// ignored. After a new one every page's pictures have other ids, so each has to be set again.
    pub fn rescale(&mut self, scale: f32) -> bool {
        let new = scale.is_finite() && scale > 0.0 && scale.to_bits() != self.scale.to_bits();
        if new {
            self.scale = scale;
        }
        new
    }

    /// The picture of a request at the scale of the window.
    #[must_use]
    pub fn id(&self, request: &PictureRequest) -> PictureId {
        let bucket = match request.size {
            PictureSize::Grid => SizeBucket::Grid,
            PictureSize::Row => SizeBucket::Row,
        };
        PictureId::new(request.key.as_str().into(), bucket, self.scale)
    }

    /// Replaces what the page of `scope` wants, and gives what to pass to [`Artwork::want`]: the page's number, which
    /// is higher for a newer page, and its pictures in the order of the requests. No requests forget the page.
    ///
    /// [`Artwork::want`]: crate::artwork::Artwork::want
    pub fn set(&mut self, scope: Scope, requests: &[PictureRequest]) -> (u64, Vec<Wanted>) {
        // The scopes of pages are positive.
        let page = u64::from(scope.0.unsigned_abs());
        if requests.is_empty() {
            self.pages.remove(&page);
        } else {
            self.pages.insert(page, requests.to_vec());
        }
        let wanted = requests
            .iter()
            .map(|request| Wanted {
                id: self.id(request),
                item: request.item,
            })
            .collect();
        (page, wanted)
    }

    /// Of the pictures that arrived, those that a page still wants, each with a request for it, in the order they
    /// arrived.
    #[must_use]
    pub fn arrived(&self, arrived: &[PictureId]) -> Vec<(PictureId, PictureRequest)> {
        arrived
            .iter()
            .filter_map(|id| {
                self.pages
                    .values()
                    .flatten()
                    // The key first: making an id of each request would copy every key.
                    .find(|request| request.key == id.key().as_ref() && self.id(request) == *id)
                    .map(|request| (id.clone(), request.clone()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::ItemId;

    const PAGE: Scope = Scope(7);
    const OTHER: Scope = Scope(12);

    fn request(key: &str, item: i64, size: PictureSize) -> PictureRequest {
        PictureRequest {
            key: key.to_owned(),
            item: ItemId(item),
            size,
        }
    }

    fn grid(key: &str, item: i64) -> PictureRequest {
        request(key, item, PictureSize::Grid)
    }

    #[test]
    fn a_picture_has_the_box_of_its_size_at_the_scale() {
        let mut wants = Wants::new();
        let poster = grid("p", 1);
        let small = request("p", 1, PictureSize::Row);
        for (scale, grid_box, row_box) in [
            (1.0, (168, 252), (48, 72)),
            (1.33, (223, 335), (64, 96)),
            (2.0, (336, 504), (96, 144)),
        ] {
            wants.rescale(scale);
            assert_eq!(wants.id(&poster).size(), grid_box);
            assert_eq!(wants.id(&small).size(), row_box);
            assert_eq!(wants.id(&poster).key().as_ref(), "p");
        }
    }

    #[test]
    fn only_another_positive_scale_counts() {
        let mut wants = Wants::default();
        assert!(!wants.rescale(1.0));
        assert!(wants.rescale(2.0));
        assert!(!wants.rescale(2.0));
        for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!wants.rescale(bad), "{bad}");
        }
        assert_eq!(wants.id(&grid("p", 1)).size(), (336, 504));
    }

    #[test]
    fn a_picture_of_the_old_scale_that_arrives_after_a_new_one_is_dropped() {
        let mut wants = Wants::new();
        let poster = grid("p", 1);
        wants.set(PAGE, std::slice::from_ref(&poster));
        let old = wants.id(&poster);
        assert!(wants.rescale(2.0));
        assert_eq!(wants.arrived(std::slice::from_ref(&old)), []);
        let new = wants.id(&poster);
        assert_eq!(wants.arrived(&[old, new.clone()]), [(new, poster)]);
    }

    #[test]
    fn a_page_wants_its_pictures_in_the_order_of_its_requests() {
        let mut wants = Wants::new();
        wants.rescale(2.0);
        let requests = [
            grid("z", 9),
            request("a", 3, PictureSize::Row),
            grid("m", 5),
        ];
        let (page, wanted) = wants.set(PAGE, &requests);
        assert_eq!(page, 7);
        let got: Vec<_> = wanted.into_iter().map(|one| (one.id, one.item)).collect();
        let expected: Vec<_> = requests
            .iter()
            .map(|one| (wants.id(one), one.item))
            .collect();
        assert_eq!(got, expected);
        let (page, wanted) = wants.set(OTHER, &[]);
        assert_eq!((page, wanted.len()), (12, 0));
    }

    #[test]
    fn arrived_pictures_come_with_their_requests_in_the_order_they_arrived() {
        let mut wants = Wants::new();
        let poster = grid("same", 4);
        let small = request("same", 4, PictureSize::Row);
        let other = grid("other", 2);
        wants.set(PAGE, &[poster.clone(), other.clone()]);
        wants.set(OTHER, std::slice::from_ref(&small));
        let ids = [
            wants.id(&small),
            wants.id(&grid("unknown", 4)),
            wants.id(&other),
            wants.id(&poster),
        ];
        assert_eq!(
            wants.arrived(&ids),
            [
                (ids[0].clone(), small),
                (ids[2].clone(), other),
                (ids[3].clone(), poster),
            ]
        );
    }

    #[test]
    fn a_picture_is_known_while_a_page_wants_it() {
        let mut wants = Wants::new();
        let shared = grid("shared", 1);
        let own = grid("own", 2);
        let next = grid("next", 3);
        wants.set(PAGE, &[shared.clone(), own.clone()]);
        wants.set(OTHER, std::slice::from_ref(&shared));
        let ids = [wants.id(&shared), wants.id(&own), wants.id(&next)];
        let arrived = |wants: &Wants| -> Vec<PictureRequest> {
            wants.arrived(&ids).into_iter().map(|one| one.1).collect()
        };
        assert_eq!(arrived(&wants), [shared.clone(), own]);
        wants.set(PAGE, std::slice::from_ref(&next));
        assert_eq!(arrived(&wants), [shared.clone(), next.clone()]);
        wants.set(OTHER, &[]);
        assert_eq!(arrived(&wants), [next]);
        wants.set(PAGE, &[]);
        assert_eq!(arrived(&wants), []);
        assert!(wants.pages.is_empty());
    }
}
