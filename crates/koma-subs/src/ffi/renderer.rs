//! Private owner for `ASS_Renderer` and borrowed frame/image views.

use std::ffi::c_int;
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::slice;

use super::library::Library;
use super::track::Track;
use super::{
    ASS_FONTPROVIDER_AUTODETECT, ASS_HINTING_NONE, ASS_OVERRIDE_DEFAULT, AssImage, AssMatrix,
    AssRenderer, FfiError, ass_render_frame, ass_renderer_done, ass_renderer_init, ass_set_fonts,
    ass_set_frame_size, ass_set_hinting, ass_set_margins, ass_set_selective_style_override_enabled,
    ass_set_storage_size, ass_set_use_margins, change_from_raw, checked_bitmap_len, decode_colour,
    dimension, map_image_kind, non_null,
};
use crate::live;

/// Pixel margins around the video rectangle passed to libass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Margins {
    /// Top margin in pixels.
    pub top: i32,
    /// Bottom margin in pixels.
    pub bottom: i32,
    /// Left margin in pixels.
    pub left: i32,
    /// Right margin in pixels.
    pub right: i32,
}

/// Frame size, storage size and margins used to configure libass rendering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RendererConfig {
    /// Output frame width in pixels.
    pub width: u32,
    /// Output frame height in pixels.
    pub height: u32,
    /// Source video storage width in pixels.
    pub storage_width: u32,
    /// Source video storage height in pixels.
    pub storage_height: u32,
    /// Margins around the video rectangle.
    pub margins: Margins,
}

/// What changed relative to the previous rendered frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Neither positions nor content changed.
    None,
    /// Positions may have changed, content is unchanged.
    Position,
    /// Content may have changed.
    Content,
}

/// Kind of bitmap layer produced by libass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageKind {
    /// Glyph fill layer.
    Character,
    /// Outline stroke layer.
    Outline,
    /// Drop-shadow layer.
    Shadow,
}

/// Rendered frame metadata and borrowed image list from [`crate::Session::render`].
pub struct Frame<'a> {
    head: *mut AssImage,
    change: Change,
    matrix: AssMatrix,
    _lifetime: PhantomData<&'a AssImage>,
}

impl Frame<'_> {
    /// Returns whether positions or content changed since the previous render.
    #[must_use]
    pub fn change(&self) -> Change {
        self.change
    }

    /// Returns the track's `YCbCr Matrix` header value.
    #[must_use]
    pub fn matrix(&self) -> AssMatrix {
        self.matrix
    }

    /// Returns an iterator over valid rendered images in draw order.
    #[must_use]
    pub fn images(&self) -> Images<'_> {
        Images::from_raw(self.head)
    }
}

/// One valid libass bitmap image backed by a checked slice excluding trailing stride padding.
///
/// libass packs `ASS_Image.color` as `0xRRGGBBTT` where `TT` is transparency; [`Image::colour`]
/// returns `[R, G, B]` and [`Image::opacity`] returns `255 - TT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image<'a> {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    stride: usize,
    colour: [u8; 3],
    opacity: u8,
    kind: ImageKind,
    bitmap: &'a [u8],
}

impl<'a> Image<'a> {
    /// Horizontal placement inside the frame in pixels.
    #[must_use]
    pub fn x(&self) -> i32 {
        self.x
    }

    /// Vertical placement inside the frame in pixels.
    #[must_use]
    pub fn y(&self) -> i32 {
        self.y
    }

    /// Visible bitmap width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Visible bitmap height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Straight RGB colour decoded from `0xRRGGBBTT`.
    #[must_use]
    pub fn colour(&self) -> [u8; 3] {
        self.colour
    }

    /// Straight opacity (`255 - TT`) decoded from `0xRRGGBBTT`.
    #[must_use]
    pub fn opacity(&self) -> u8 {
        self.opacity
    }

    /// Layer kind (`Character`, `Outline` or `Shadow`).
    #[must_use]
    pub fn kind(&self) -> ImageKind {
        self.kind
    }

    /// Returns the visible `width` alpha bytes for `row`, or `None` when `row >= height`.
    #[must_use]
    pub fn row(&self, row: usize) -> Option<&'a [u8]> {
        if row >= self.height as usize {
            return None;
        }
        let start = row * self.stride;
        Some(&self.bitmap[start..start + self.width as usize])
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)] // mirrors Image fields directly for test fixtures
    pub(crate) fn from_test_slice(
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        stride: usize,
        colour: [u8; 3],
        opacity: u8,
        kind: ImageKind,
        bitmap: &'a [u8],
    ) -> Self {
        assert!(width > 0 && height > 0 && stride >= width as usize);
        assert_eq!(
            bitmap.len(),
            stride * (height as usize - 1) + width as usize
        );
        Self {
            x,
            y,
            width,
            height,
            stride,
            colour,
            opacity,
            kind,
            bitmap,
        }
    }
}

/// Iterator over valid [`Image`] entries produced by libass for a single frame.
pub struct Images<'a> {
    next: *mut AssImage,
    _lifetime: PhantomData<&'a AssImage>,
}

impl Images<'_> {
    pub(super) fn from_raw(head: *mut AssImage) -> Self {
        Self {
            next: head,
            _lifetime: PhantomData,
        }
    }
}

impl<'a> Iterator for Images<'a> {
    type Item = Image<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.next.is_null() {
            // SAFETY: `self.next` points to an `ASS_Image` owned by libass for lifetime `'a`
            // (until the next render or renderer drop).
            let raw = unsafe { &*self.next };
            self.next = raw.next;
            if let Some(image) = image_from_raw(raw) {
                return Some(image);
            }
        }
        None
    }
}

fn image_from_raw<'a>(raw: &AssImage) -> Option<Image<'a>> {
    let kind = map_image_kind(raw.type_)?;
    if raw.bitmap.is_null() {
        return None;
    }
    let total_len = checked_bitmap_len(raw.w, raw.h, raw.stride)?;
    let (colour, opacity) = decode_colour(raw.color);
    // SAFETY: `checked_bitmap_len` verified `w > 0`, `h > 0`, `stride >= w` and no `c_int`
    // overflow; libass guarantees `stride * (h - 1) + w` initialised visible bytes (with no
    // guarantee of trailing stride padding on the last row).
    let bitmap = unsafe { slice::from_raw_parts(raw.bitmap, total_len) };
    // `checked_bitmap_len` already guaranteed `w > 0`, `h > 0` and `stride >= w > 0`.
    #[allow(clippy::cast_sign_loss)]
    Some(Image {
        x: raw.dst_x,
        y: raw.dst_y,
        width: raw.w as u32,
        height: raw.h as u32,
        stride: raw.stride as usize,
        colour,
        opacity,
        kind,
        bitmap,
    })
}

pub(super) struct Renderer(NonNull<AssRenderer>);

impl Renderer {
    pub(super) fn new(library: &Library, config: RendererConfig) -> Result<Self, FfiError> {
        // SAFETY: `library.as_ptr()` is a live `ASS_Library`.
        non_null(unsafe { ass_renderer_init(library.as_ptr()) }).and_then(|raw| {
            live::opened();
            let mut renderer = Self(raw);
            renderer.configure(config).map(|()| {
                // SAFETY: `renderer.0` is a live `ASS_Renderer`; the default family is a static
                // NUL-terminated string.
                unsafe {
                    ass_set_fonts(
                        renderer.0.as_ptr(),
                        ptr::null(),
                        c"Instrument Sans".as_ptr(),
                        ASS_FONTPROVIDER_AUTODETECT,
                        ptr::null(),
                        1,
                    );
                    ass_set_hinting(renderer.0.as_ptr(), ASS_HINTING_NONE);
                    ass_set_selective_style_override_enabled(
                        renderer.0.as_ptr(),
                        ASS_OVERRIDE_DEFAULT,
                    );
                }
                renderer
            })
        })
    }

    pub(super) fn configure(&mut self, config: RendererConfig) -> Result<(), FfiError> {
        let width = dimension(config.width)?;
        let height = dimension(config.height)?;
        let storage_width = dimension(config.storage_width)?;
        let storage_height = dimension(config.storage_height)?;
        let m = config.margins;
        // SAFETY: `self.0` is a live `ASS_Renderer`.
        unsafe {
            ass_set_frame_size(self.0.as_ptr(), width, height);
            ass_set_margins(self.0.as_ptr(), m.top, m.bottom, m.left, m.right);
            ass_set_use_margins(self.0.as_ptr(), 0);
            ass_set_storage_size(self.0.as_ptr(), storage_width, storage_height);
        }
        Ok(())
    }

    pub(super) fn render(&mut self, track: &Track, time_ms: i64) -> Frame<'_> {
        let mut detect_change: c_int = 0;
        // SAFETY: `self.0` is a live `ASS_Renderer` and `track.as_ptr()` is a live `ASS_Track`
        // belonging to the same `ASS_Library`. The returned image list stays valid until the
        // next call to `ass_render_frame` or `ass_renderer_done`, tied to `&mut self` via `'_`.
        let head = unsafe {
            ass_render_frame(
                self.0.as_ptr(),
                track.as_ptr(),
                time_ms,
                ptr::addr_of_mut!(detect_change),
            )
        };
        Frame {
            head,
            change: change_from_raw(detect_change),
            matrix: track.matrix(),
            _lifetime: PhantomData,
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: `self.0` is uniquely owned by `self` and dropped before its `Library`.
        unsafe {
            ass_renderer_done(self.0.as_ptr());
        }
        live::closed();
    }
}
