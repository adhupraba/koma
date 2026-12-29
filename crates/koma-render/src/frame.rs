//! Software-decoded picture description and validation before GPU upload (step 5 design, sections 5.1 and 5.4).

use koma_core::hw::{CropRect, HwSurface, SemiPlanarFormat};
use koma_core::{ColourDescription, HdrMetadata, PixelFormat};

/// One plane of a software-decoded frame: borrowed sample bytes and the byte stride between rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane<'a> {
    /// The plane's sample bytes, in row-major order.
    pub data: &'a [u8],
    /// Bytes from the start of one row to the start of the next.
    pub stride: usize,
}

/// A decoded software picture and the metadata the renderer needs to show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceFrame<'a> {
    /// How the samples are laid out across the three planes.
    pub format: PixelFormat,
    /// The luma width, in samples.
    pub width: u32,
    /// The luma height, in rows.
    pub height: u32,
    /// The three planes: luma (`Y`) first, then `Cb` and `Cr`.
    pub planes: [Plane<'a>; 3],
    /// Sample aspect ratio `(numerator, denominator)`; a zero part counts as `1:1`.
    pub sample_aspect: (u32, u32),
    /// The stream's colour description; unstated parts are resolved by [`crate::colour::resolve`].
    pub colour: ColourDescription,
    /// Static HDR metadata from the stream or frame, if any.
    pub hdr: HdrMetadata,
}

/// A hardware-decoded surface and the metadata the renderer needs to show it.
#[derive(Debug)]
pub struct GpuFrame<'a> {
    /// Borrowed zero-copy hardware surface from the decoder.
    pub surface: HwSurface<'a>,
    /// Sample aspect ratio `(numerator, denominator)`; a zero part counts as `1:1`.
    pub sample_aspect: (u32, u32),
    /// The stream's colour description; unstated parts are resolved by [`crate::colour::resolve`].
    pub colour: ColourDescription,
    /// Static HDR metadata from the stream or frame, if any.
    pub hdr: HdrMetadata,
}

impl<'a> GpuFrame<'a> {
    /// Wraps an optional borrowed [`HwSurface`] together with its frame metadata.
    #[must_use]
    pub fn from_surface(
        surface: Option<HwSurface<'a>>,
        sample_aspect: (u32, u32),
        colour: ColourDescription,
        hdr: HdrMetadata,
    ) -> Option<Self> {
        Some(Self {
            surface: surface?,
            sample_aspect,
            colour,
            hdr,
        })
    }
}

/// A borrowed semi-planar 4:2:0 (`NV12` or `P010`) picture with explicit coded dimensions and visible crop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SemiPlanarFrame<'a> {
    /// Semi-planar 4:2:0 layout (`Nv12` 8-bit or `P010` 10-bit in the upper bits of 16-bit components).
    pub format: SemiPlanarFormat,
    /// Full coded luma width in samples (may exceed `crop.width` due to hardware alignment padding).
    pub coded_width: u32,
    /// Full coded luma height in rows (may exceed `crop.height` due to hardware alignment padding).
    pub coded_height: u32,
    /// Visible pixel rectangle inside `(coded_width, coded_height)`.
    pub crop: CropRect,
    /// Full-size luma (`Y`) plane.
    pub y_plane: Plane<'a>,
    /// Half-width, half-height interleaved `CbCr` plane.
    pub uv_plane: Plane<'a>,
    /// Sample aspect ratio `(numerator, denominator)`; a zero part counts as `1:1`.
    pub sample_aspect: (u32, u32),
    /// The stream's colour description; unstated parts are resolved by [`crate::colour::resolve`].
    pub colour: ColourDescription,
    /// Static HDR metadata from the stream or frame, if any.
    pub hdr: HdrMetadata,
}

/// Why a frame or target cannot be rendered. Messages carry no user data (ADR-0028).
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RenderError {
    /// The frame's pixel format is not one Koma renders.
    #[error("unsupported pixel format")]
    UnsupportedFormat,
    /// A plane's stride or byte length does not fit the frame's dimensions and format.
    #[error("plane {plane} does not match the frame dimensions")]
    PlaneMismatch {
        /// The index of the plane that failed validation (0 luma, 1 `Cb`, 2 `Cr`).
        plane: usize,
    },
    /// The target texture has zero width or height.
    #[error("render target is empty")]
    EmptyTarget,
    /// All pre-allocated staging buffers are currently in use, or none can be mapped because the device is lost.
    #[error("staging ring is full")]
    StagingFull,
    /// No compatible GPU adapter (hardware or software) was found.
    #[error("no GPU adapter found")]
    NoAdapter,
    /// Opening a logical GPU device on the selected adapter failed.
    #[error("failed to open GPU device")]
    DeviceOpen,
    /// Zero-copy import or synchronisation of a hardware surface failed.
    #[error("failed to import hardware surface")]
    HardwareImport,
    /// The glass target texture does not suit the draw (step 5 design, section 7.7).
    #[error("glass target does not suit the draw")]
    GlassTarget,
    /// A subtitle image's byte length or content box does not fit its size, or a side exceeds the device's texture
    /// limit.
    #[error("subtitle image does not fit its size")]
    SubtitleImage,
    /// A picture has no pixels, the wrong number of bytes, or is over a limit of the device.
    #[error("picture does not fit its size")]
    Picture,
}

fn check_plane_bounds(
    plane: Plane<'_>,
    row_bytes: usize,
    rows: u32,
    index: usize,
) -> Result<(), RenderError> {
    if plane.stride < row_bytes {
        return Err(RenderError::PlaneMismatch { plane: index });
    }
    let required = usize::try_from(rows - 1)
        .ok()
        .and_then(|extra_rows| extra_rows.checked_mul(plane.stride))
        .and_then(|offset| offset.checked_add(row_bytes));
    if required.is_none_or(|needed| plane.data.len() < needed) {
        return Err(RenderError::PlaneMismatch { plane: index });
    }
    Ok(())
}

impl SourceFrame<'_> {
    /// Checks that the frame's pixel format is supported, its dimensions are non-zero, and each of the three planes
    /// has a row stride and byte length that fit those dimensions.
    ///
    /// # Errors
    /// - [`RenderError::UnsupportedFormat`] when `self.format` is not one of the planar YUV formats Koma renders
    ///   (such as [`PixelFormat::Other`]).
    /// - [`RenderError::PlaneMismatch`] when `self.width` or `self.height` is zero (reported on plane 0), when a
    ///   plane's stride is below one row of samples, or when its data ends before the last byte of the last row.
    pub fn check(&self) -> Result<(), RenderError> {
        let mut shapes = [(0_usize, 0_u32); 3];
        for (index, slot) in shapes.iter_mut().enumerate() {
            let Some((row_bytes, rows)) = self
                .format
                .plane_row_bytes(index, self.width)
                .zip(self.format.plane_rows(index, self.height))
            else {
                return Err(RenderError::UnsupportedFormat);
            };
            *slot = (row_bytes, rows);
        }
        if self.width == 0 || self.height == 0 {
            return Err(RenderError::PlaneMismatch { plane: 0 });
        }
        for (index, (&plane, (row_bytes, rows))) in self.planes.iter().zip(shapes).enumerate() {
            check_plane_bounds(plane, row_bytes, rows, index)?;
        }
        Ok(())
    }
}

impl SemiPlanarFrame<'_> {
    /// Checks that `self.crop` fits inside `(coded_width, coded_height)` with non-zero visible dimensions and that
    /// both `y_plane` and `uv_plane` have row strides and byte lengths covering the coded dimensions.
    ///
    /// # Errors
    /// Returns [`RenderError::PlaneMismatch`] on plane `0` when `crop` is empty or outside the coded dimensions or
    /// when `y_plane` is too narrow/short, and on plane `1` when `uv_plane` is too narrow/short.
    pub fn check(&self) -> Result<(), RenderError> {
        if !self.crop.fits_in(self.coded_width, self.coded_height) {
            return Err(RenderError::PlaneMismatch { plane: 0 });
        }
        let bpc = self.format.bytes_per_component();
        let y_row_bytes = (self.coded_width as usize) * bpc;
        check_plane_bounds(self.y_plane, y_row_bytes, self.coded_height, 0)?;

        let (chroma_w, chroma_h) =
            SemiPlanarFormat::chroma_dimensions(self.coded_width, self.coded_height);
        let uv_row_bytes = (chroma_w as usize) * (2 * bpc);
        check_plane_bounds(self.uv_plane, uv_row_bytes, chroma_h, 1)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tight_buffers(format: PixelFormat, width: u32, height: u32) -> ([Vec<u8>; 3], [usize; 3]) {
        let mut strides = [0_usize; 3];
        let mut buffers = [Vec::new(), Vec::new(), Vec::new()];
        for index in 0..3 {
            let row_bytes = format.plane_row_bytes(index, width).unwrap();
            let rows = format.plane_rows(index, height).unwrap() as usize;
            strides[index] = row_bytes;
            buffers[index] = vec![0_u8; row_bytes * rows];
        }
        (buffers, strides)
    }

    fn frame_from(
        format: PixelFormat,
        width: u32,
        height: u32,
        buffers: &[Vec<u8>; 3],
        strides: [usize; 3],
    ) -> SourceFrame<'_> {
        SourceFrame {
            format,
            width,
            height,
            planes: [
                Plane {
                    data: &buffers[0],
                    stride: strides[0],
                },
                Plane {
                    data: &buffers[1],
                    stride: strides[1],
                },
                Plane {
                    data: &buffers[2],
                    stride: strides[2],
                },
            ],
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        }
    }

    #[test]
    fn other_format_is_unsupported_even_when_empty() {
        let empty = [Vec::new(), Vec::new(), Vec::new()];
        let frame = frame_from(PixelFormat::Other, 0, 0, &empty, [0; 3]);
        assert_eq!(frame.check(), Err(RenderError::UnsupportedFormat));

        let sized = frame_from(PixelFormat::Other, 16, 16, &empty, [16; 3]);
        assert_eq!(sized.check(), Err(RenderError::UnsupportedFormat));
    }

    #[test]
    fn zero_width_or_height_is_rejected_on_plane_zero() {
        let empty = [Vec::new(), Vec::new(), Vec::new()];
        let zero_w = frame_from(PixelFormat::Yuv420p, 0, 16, &empty, [0; 3]);
        assert_eq!(zero_w.check(), Err(RenderError::PlaneMismatch { plane: 0 }));

        let zero_h = frame_from(PixelFormat::Yuv420p, 16, 0, &empty, [16; 3]);
        assert_eq!(zero_h.check(), Err(RenderError::PlaneMismatch { plane: 0 }));
    }

    #[test]
    fn odd_420_frame_rounds_chroma_up_and_rejects_short_planes() {
        let (buffers, strides) = tight_buffers(PixelFormat::Yuv420p, 1919, 1079);
        assert_eq!(strides, [1919, 960, 960]);
        assert_eq!(buffers[0].len(), 1919 * 1079);
        assert_eq!(buffers[1].len(), 960 * 540);
        assert_eq!(buffers[2].len(), 960 * 540);

        let valid = frame_from(PixelFormat::Yuv420p, 1919, 1079, &buffers, strides);
        assert_eq!(valid.check(), Ok(()));

        for plane in 0..3 {
            let mut short = valid;
            short.planes[plane].data = &buffers[plane][..buffers[plane].len() - 1];
            assert_eq!(short.check(), Err(RenderError::PlaneMismatch { plane }));
        }
    }

    #[test]
    fn stride_below_row_length_is_rejected_even_with_large_buffer() {
        let (buffers, strides) = tight_buffers(PixelFormat::Yuv420p10, 16, 16);
        let valid = frame_from(PixelFormat::Yuv420p10, 16, 16, &buffers, strides);
        assert_eq!(valid.check(), Ok(()));

        for (plane, &stride) in strides.iter().enumerate() {
            let mut narrow = valid;
            narrow.planes[plane].stride = stride - 1;
            assert_eq!(narrow.check(), Err(RenderError::PlaneMismatch { plane }));
        }
    }

    #[test]
    fn padded_stride_needs_only_up_to_the_last_visible_byte() {
        // 4 × 4 Yuv420p: luma is 4 × 4 (stride 8 → needs 3*8 + 4 = 28), chroma is 2 × 2 (stride 6 → needs 1*6 + 2 = 8).
        let buffers = [vec![0_u8; 28], vec![0_u8; 8], vec![0_u8; 8]];
        let strides = [8, 6, 6];
        let valid = frame_from(PixelFormat::Yuv420p, 4, 4, &buffers, strides);
        assert_eq!(valid.check(), Ok(()));

        let mut short_luma = valid;
        short_luma.planes[0].data = &buffers[0][..27];
        assert_eq!(
            short_luma.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );

        let mut short_chroma = valid;
        short_chroma.planes[2].data = &buffers[2][..7];
        assert_eq!(
            short_chroma.check(),
            Err(RenderError::PlaneMismatch { plane: 2 })
        );

        // Extra trailing padding beyond the last visible byte is also valid.
        let oversized = [vec![0_u8; 32], vec![0_u8; 12], vec![0_u8; 12]];
        let with_tail = frame_from(PixelFormat::Yuv420p, 4, 4, &oversized, strides);
        assert_eq!(with_tail.check(), Ok(()));
    }

    #[test]
    fn single_row_frame_accepts_padded_stride_with_one_row_of_bytes() {
        let buffers = [vec![0_u8; 1], vec![0_u8; 1], vec![0_u8; 1]];
        let frame = frame_from(PixelFormat::Yuv420p, 1, 1, &buffers, [64, 64, 64]);
        assert_eq!(frame.check(), Ok(()));
    }

    #[test]
    fn stride_arithmetic_overflow_is_rejected_as_plane_mismatch() {
        let buffers = [vec![0_u8; 64], vec![0_u8; 64], vec![0_u8; 64]];
        // Multiplication overflow on plane 0: (rows - 1) * stride overflows for rows = 4, stride = usize::MAX.
        let mul_overflow = frame_from(PixelFormat::Yuv420p, 4, 4, &buffers, [usize::MAX, 2, 2]);
        assert_eq!(
            mul_overflow.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );

        // Addition overflow on plane 1: (2 - 1) * (usize::MAX - 1) + 2 overflows usize.
        let add_overflow = frame_from(PixelFormat::Yuv420p, 4, 4, &buffers, [4, usize::MAX - 1, 2]);
        assert_eq!(
            add_overflow.check(),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );

        // Maximum dimensions in 10-bit 4:2:0: (rows - 1) * row_bytes exceeds usize::MAX.
        let max_stride = usize::try_from(u32::MAX).unwrap() * 2;
        let max_dims = frame_from(
            PixelFormat::Yuv420p10,
            u32::MAX,
            u32::MAX,
            &buffers,
            [max_stride; 3],
        );
        assert_eq!(
            max_dims.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );
    }

    #[test]
    fn every_supported_yuv_format_passes_check_at_odd_size() {
        let formats = [
            PixelFormat::Yuv420p,
            PixelFormat::Yuv422p,
            PixelFormat::Yuv444p,
            PixelFormat::Yuv420p10,
            PixelFormat::Yuv422p10,
            PixelFormat::Yuv444p10,
            PixelFormat::Yuv420p12,
            PixelFormat::Yuv422p12,
            PixelFormat::Yuv444p12,
        ];
        for format in formats {
            let (buffers, strides) = tight_buffers(format, 19, 11);
            let frame = frame_from(format, 19, 11, &buffers, strides);
            assert_eq!(frame.check(), Ok(()), "{format:?}");
        }
    }

    #[test]
    fn error_messages_carry_no_user_data() {
        assert_eq!(
            RenderError::UnsupportedFormat.to_string(),
            "unsupported pixel format"
        );
        assert_eq!(
            RenderError::PlaneMismatch { plane: 1 }.to_string(),
            "plane 1 does not match the frame dimensions"
        );
        assert_eq!(
            RenderError::EmptyTarget.to_string(),
            "render target is empty"
        );
        assert_eq!(RenderError::StagingFull.to_string(), "staging ring is full");
        assert_eq!(RenderError::NoAdapter.to_string(), "no GPU adapter found");
        assert_eq!(
            RenderError::DeviceOpen.to_string(),
            "failed to open GPU device"
        );
        assert_eq!(
            RenderError::HardwareImport.to_string(),
            "failed to import hardware surface"
        );
        assert_eq!(
            RenderError::GlassTarget.to_string(),
            "glass target does not suit the draw"
        );
        assert_eq!(
            RenderError::SubtitleImage.to_string(),
            "subtitle image does not fit its size"
        );
        assert_eq!(
            RenderError::Picture.to_string(),
            "picture does not fit its size"
        );
    }

    fn make_semi_buffers(
        format: SemiPlanarFormat,
        coded_w: u32,
        coded_h: u32,
        extra_y: usize,
        extra_uv: usize,
    ) -> (Vec<u8>, Vec<u8>, usize, usize) {
        let bpc = format.bytes_per_component();
        let (cw, ch) = SemiPlanarFormat::chroma_dimensions(coded_w, coded_h);
        let y_stride = (coded_w as usize) * bpc + extra_y;
        let uv_stride = (cw as usize) * (2 * bpc) + extra_uv;
        (
            vec![0_u8; y_stride * (coded_h as usize)],
            vec![0_u8; uv_stride * (ch as usize)],
            y_stride,
            uv_stride,
        )
    }

    #[test]
    fn semi_planar_check_accepts_valid_nv12_and_p010() {
        for (format, cw, ch, crop) in [
            (
                SemiPlanarFormat::P010,
                1920,
                1088,
                CropRect::full(1920, 1080),
            ),
            (
                SemiPlanarFormat::Nv12,
                384,
                256,
                CropRect {
                    left: 16,
                    top: 12,
                    width: 320,
                    height: 180,
                },
            ),
            (
                SemiPlanarFormat::Nv12,
                19,
                11,
                CropRect {
                    left: 1,
                    top: 1,
                    width: 17,
                    height: 9,
                },
            ),
            (SemiPlanarFormat::P010, 1, 1, CropRect::full(1, 1)),
        ] {
            let (y_buf, uv_buf, y_stride, uv_stride) = make_semi_buffers(format, cw, ch, 16, 16);
            let frame = SemiPlanarFrame {
                format,
                coded_width: cw,
                coded_height: ch,
                crop,
                y_plane: Plane {
                    data: &y_buf,
                    stride: y_stride,
                },
                uv_plane: Plane {
                    data: &uv_buf,
                    stride: uv_stride,
                },
                sample_aspect: (1, 1),
                colour: ColourDescription::default(),
                hdr: HdrMetadata::default(),
            };
            assert_eq!(frame.check(), Ok(()), "{format:?} {cw}x{ch}");
        }
    }

    #[test]
    fn semi_planar_check_rejects_bad_crop_and_short_planes() {
        let (y_buf, uv_buf, y_stride, uv_stride) =
            make_semi_buffers(SemiPlanarFormat::Nv12, 16, 16, 0, 0);
        let base = SemiPlanarFrame {
            format: SemiPlanarFormat::Nv12,
            coded_width: 16,
            coded_height: 16,
            crop: CropRect::full(16, 16),
            y_plane: Plane {
                data: &y_buf,
                stride: y_stride,
            },
            uv_plane: Plane {
                data: &uv_buf,
                stride: uv_stride,
            },
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        };
        for bad_crop in [
            CropRect::full(0, 16),
            CropRect::full(16, 0),
            CropRect::full(17, 16),
            CropRect::full(16, 17),
            CropRect {
                left: 8,
                top: 0,
                width: 9,
                height: 16,
            },
            CropRect {
                left: u32::MAX,
                top: 0,
                width: 1,
                height: 1,
            },
        ] {
            let mut f = base;
            f.crop = bad_crop;
            assert_eq!(f.check(), Err(RenderError::PlaneMismatch { plane: 0 }));
        }

        let mut short_y_stride = base;
        short_y_stride.y_plane.stride -= 1;
        assert_eq!(
            short_y_stride.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );

        let mut short_y_data = base;
        short_y_data.y_plane.data = &y_buf[..y_buf.len() - 1];
        assert_eq!(
            short_y_data.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );

        let mut short_uv_stride = base;
        short_uv_stride.uv_plane.stride -= 1;
        assert_eq!(
            short_uv_stride.check(),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );

        let mut short_uv_data = base;
        short_uv_data.uv_plane.data = &uv_buf[..uv_buf.len() - 1];
        assert_eq!(
            short_uv_data.check(),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );

        let mut uv_overflow = base;
        uv_overflow.uv_plane.stride = usize::MAX;
        assert_eq!(
            uv_overflow.check(),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );
    }

    #[test]
    fn semi_planar_check_rejects_short_p010_strides() {
        // P010 has 2 bytes per component (Y row = 32 bytes, UV row = 32 bytes for 16x16); verify exact boundary.
        let (p010_y, p010_uv, p010_ys, p010_uvs) =
            make_semi_buffers(SemiPlanarFormat::P010, 16, 16, 0, 0);
        let p010 = SemiPlanarFrame {
            format: SemiPlanarFormat::P010,
            coded_width: 16,
            coded_height: 16,
            crop: CropRect::full(16, 16),
            y_plane: Plane {
                data: &p010_y,
                stride: p010_ys,
            },
            uv_plane: Plane {
                data: &p010_uv,
                stride: p010_uvs,
            },
            sample_aspect: (1, 1),
            colour: ColourDescription::default(),
            hdr: HdrMetadata::default(),
        };
        let mut p010_short_y = p010;
        p010_short_y.y_plane.stride = 31;
        assert_eq!(
            p010_short_y.check(),
            Err(RenderError::PlaneMismatch { plane: 0 })
        );
        let mut p010_short_uv = p010;
        p010_short_uv.uv_plane.stride = 31;
        assert_eq!(
            p010_short_uv.check(),
            Err(RenderError::PlaneMismatch { plane: 1 })
        );
    }
}
