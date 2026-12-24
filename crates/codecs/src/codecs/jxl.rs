//! JPEG XL. Decoded by `jxl-oxide` (pure Rust), both the bare codestream and the box container
//! (with its EXIF and XMP). Encoded by libjxl behind the `jxl` feature: see
//! [`crate::ASYMMETRIC_EXCEPTIONS`].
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
    img.meta = aux_metadata(&jxl);
    if !jxl.is_loading_done() {
        img.warnings.push(DecodeWarning::Truncated { format: F });
    } else if jxl.num_loaded_keyframes() > 1 {
        img.warnings.push(DecodeWarning::MoreFrames { total: u32::try_from(jxl.num_loaded_keyframes()).ok() });
    }
    Ok(img)
}

/// The file's EXIF and XMP, without decoding the picture.
pub(crate) fn metadata(bytes: &[u8]) -> Option<Metadata> {
    std::panic::catch_unwind(|| JxlImage::builder().read(bytes).ok().map(|jxl| aux_metadata(&jxl))).ok().flatten()
}

/// Damaged metadata is dropped; the picture still opens.
fn aux_metadata(jxl: &JxlImage) -> Metadata {
    let exif = match jxl.aux_boxes().first_exif() {
        Ok(AuxBoxData::Data(e)) => e.payload().get(e.tiff_header_offset() as usize..).map(|e| crate::orientation::upright_exif(e).into_owned()),
        _ => None,
    };
    let xmp = match jxl.aux_boxes().first_xml() {
        AuxBoxData::Data(x) => std::str::from_utf8(x).ok().map(|x| crate::orientation::upright_xmp(x).into_owned()),
        _ => None,
    };
    Metadata { exif, xmp, ..Default::default() }
}

fn samples<S: FrameBufferSample + Default + Clone>(stream: &mut ImageStream<'_>, n: usize) -> Result<Vec<S>, CodecError> {
    let mut buf = vec![S::default(); n];
    if stream.write_to_buffer(&mut buf) != n {
        return Err(CodecError::malformed(F, "image data ends early"));
    }
    Ok(buf)
}

/// libjxl's quality scale as a Butteraugli distance (`JxlEncoderDistanceFromQuality`).
#[cfg(all(feature = "jxl", not(target_arch = "wasm32")))]
fn distance(quality: u8) -> f32 {
    let q = f32::from(quality.min(100));
    if q >= 30.0 { 0.1 + (100.0 - q) * 0.09 } else { 53.0 / 3000.0 * q * q - 23.0 / 20.0 * q + 25.0 }
}

#[cfg(all(feature = "jxl", not(target_arch = "wasm32")))]
pub(crate) fn encode(src: &Image, plan: crate::fidelity::Plan, opts: &crate::options::EncodeOptions) -> Result<Vec<u8>, CodecError> {
    use gamut_core::{Dimensions, EncodeImage, Gray8, Gray16, GrayAlpha8, GrayAlpha16, ImageRef, Rgb8, Rgb16, Rgba8, Rgba16};
    use gamut_jxl::{ColorSpec, Container, Distance, JxlEncoder};
    let err = |e: gamut_core::Error| CodecError::encode(F, e);
    let img = src.converted(plan.layout, plan.sample);
    let mut enc = if opts.jxl_quality >= 100 { JxlEncoder::lossless() } else { JxlEncoder::lossy(Distance::new(distance(opts.jxl_quality)).map_err(err)?) };
    if opts.embed_icc
        && let Some(icc) = &img.icc
        // A profile for another kind of picture would make the encoder refuse the save.
        && icc.get(16..20) == Some(if matches!(plan.layout, ChannelLayout::Gray | ChannelLayout::GrayA) { b"GRAY".as_slice() } else { b"RGB ".as_slice() })
    {
        enc = enc.with_color(ColorSpec::Icc(icc.clone()));
    }
    if opts.embed_metadata {
        // The pixels are written as they are shown: never let a viewer rotate them again.
        let exif = img.meta.exif.as_deref().filter(|e| !e.is_empty()).map(crate::orientation::upright_exif);
        let xmp = img.meta.xmp.as_deref().filter(|x| !x.is_empty()).map(crate::orientation::upright_xmp);
        if exif.is_some() || xmp.is_some() {
            enc = enc.with_container(Container::IsoBmff);
        }
        if let Some(e) = exif {
            enc = enc.with_exif(&e);
        }
        if let Some(x) = xmp {
            enc = enc.with_xmp(&x);
        }
    }
    let (width, height) = img.dimensions();
    let dims = Dimensions { width, height };
    let mut out = Vec::new();
    if plan.sample == SampleType::U8 {
        let d = img.data();
        match plan.layout {
            ChannelLayout::Gray => enc.encode_image(ImageRef::<Gray8>::new(d, dims).map_err(err)?, &mut out),
            ChannelLayout::GrayA => enc.encode_image(ImageRef::<GrayAlpha8>::new(d, dims).map_err(err)?, &mut out),
            ChannelLayout::Rgb => enc.encode_image(ImageRef::<Rgb8>::new(d, dims).map_err(err)?, &mut out),
            ChannelLayout::Rgba => enc.encode_image(ImageRef::<Rgba8>::new(d, dims).map_err(err)?, &mut out),
            l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
        }
    } else {
        let d: Vec<u16> = img.data().as_chunks::<2>().0.iter().map(|b| u16::from_ne_bytes(*b)).collect();
        match plan.layout {
            ChannelLayout::Gray => enc.encode_image(ImageRef::<Gray16>::new(&d, dims).map_err(err)?, &mut out),
            ChannelLayout::GrayA => enc.encode_image(ImageRef::<GrayAlpha16>::new(&d, dims).map_err(err)?, &mut out),
            ChannelLayout::Rgb => enc.encode_image(ImageRef::<Rgb16>::new(&d, dims).map_err(err)?, &mut out),
            ChannelLayout::Rgba => enc.encode_image(ImageRef::<Rgba16>::new(&d, dims).map_err(err)?, &mut out),
            l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
        }
    }
    .map_err(err)?;
    Ok(out)
}
