//! JPEG XL, read-only: see [`crate::ASYMMETRIC_EXCEPTIONS`]. Decoded by `jxl-oxide` (pure Rust),
//! both the bare codestream and the box container (with its EXIF and XMP).
//!
//! JPEG XL records orientation in the codestream and the decoder always applies it, so (as in
//! HEIF) the EXIF Orientation is rewritten to 1; applying it too would turn the photo twice.
//! That also holds with `keep_orientation`: the pixels are upright, so the metadata says so.

use jxl_oxide::image::BitDepth;
use jxl_oxide::{AllocTracker, AuxBoxData, FrameBufferSample, ImageStream, JxlImage, PixelFormat};

use crate::Format;
use crate::error::CodecError;
use crate::image::{ChannelLayout, DecodeWarning, Image, Metadata, SampleType};
use crate::options::Limits;

const F: Format = Format::Jxl;

/// A panic inside the decoder is reported as a malformed file, never a crash.
pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_unguarded(bytes, limits)))
        .unwrap_or_else(|_| Err(CodecError::malformed(F, "the JPEG XL decoder failed on this file")))
}

fn decode_unguarded(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let bad = |e: Box<dyn std::error::Error + Send + Sync>| CodecError::malformed(F, e);
    let jxl = JxlImage::builder().alloc_tracker(AllocTracker::with_limit(limits.alloc_usize())).read(bytes).map_err(bad)?;
    let layout = match jxl.pixel_format() {
        PixelFormat::Gray => ChannelLayout::Gray,
        PixelFormat::Graya => ChannelLayout::GrayA,
        PixelFormat::Rgb => ChannelLayout::Rgb,
        PixelFormat::Rgba => ChannelLayout::Rgba,
        PixelFormat::Cmyk | PixelFormat::Cmyka => return Err(CodecError::unsupported(F, "CMYK JPEG XL images")),
    };
    let sample = match jxl.image_header().metadata.bit_depth {
        BitDepth::IntegerSample { bits_per_sample: 0..=8 } => SampleType::U8,
        BitDepth::IntegerSample { bits_per_sample: 9..=16 } => SampleType::U16,
        _ => SampleType::F32,
    };
    // Before any pixel is decoded.
    limits.check(jxl.width(), jxl.height(), layout, sample)?;

    let render = jxl.render_frame(0).map_err(bad)?;
    let mut stream = render.stream();
    let (w, h) = (stream.width(), stream.height());
    limits.check(w, h, layout, sample)?;
    if stream.channels() as usize != layout.channels() {
        return Err(CodecError::malformed(F, "unexpected channel count"));
    }
    let n = w as usize * h as usize * layout.channels();
    let data = match sample {
        SampleType::U8 => samples::<u8>(&mut stream, n)?,
        SampleType::U16 => samples::<u16>(&mut stream, n)?.into_iter().flat_map(u16::to_ne_bytes).collect(),
        _ => samples::<f32>(&mut stream, n)?.into_iter().flat_map(f32::to_ne_bytes).collect(),
    };
    let mut img = Image::from_raw(w, h, layout, sample, data)?;
    let icc = jxl.rendered_icc();
    img.icc = (!icc.is_empty()).then_some(icc);
    // Damaged metadata is dropped; the picture still opens.
    let exif = match jxl.aux_boxes().first_exif() {
        Ok(AuxBoxData::Data(e)) => e.payload().get(e.tiff_header_offset() as usize..).map(|e| crate::orientation::upright_exif(e).into_owned()),
        _ => None,
    };
    let xmp = match jxl.aux_boxes().first_xml() {
        AuxBoxData::Data(x) => std::str::from_utf8(x).ok().map(|x| crate::orientation::upright_xmp(x).into_owned()),
        _ => None,
    };
    img.meta = Metadata { exif, xmp, ..Default::default() };
    if !jxl.is_loading_done() {
        img.warnings.push(DecodeWarning::Truncated { format: F });
    } else if jxl.num_loaded_keyframes() > 1 {
        img.warnings.push(DecodeWarning::MoreFrames { total: u32::try_from(jxl.num_loaded_keyframes()).ok() });
    }
    Ok(img)
}

fn samples<S: FrameBufferSample + Default + Clone>(stream: &mut ImageStream<'_>, n: usize) -> Result<Vec<S>, CodecError> {
    let mut buf = vec![S::default(); n];
    if stream.write_to_buffer(&mut buf) != n {
        return Err(CodecError::malformed(F, "image data ends early"));
    }
    Ok(buf)
}
