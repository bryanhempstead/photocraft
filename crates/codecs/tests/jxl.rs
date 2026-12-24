//! JPEG XL decoding. The fixtures are synthetic pictures encoded by libjxl's `cjxl`:
//! `rgb16-lossless.jxl` (bare codestream, 19x13, a formula) and `rgb8-lossy-rotated.jxl`
//! (container; a 48x32 photo whose EXIF says "turn 90 degrees clockwise": blue, top-left quarter red).

use photocraft_codecs::*;

const LOSSLESS: &[u8] = include_bytes!("fixtures/rgb16-lossless.jxl");
const ROTATED: &[u8] = include_bytes!("fixtures/rgb8-lossy-rotated.jxl");

#[test]
fn jxl_is_detected() {
    assert_eq!(detect(LOSSLESS), Some(Format::Jxl), "bare codestream");
    assert_eq!(detect(ROTATED), Some(Format::Jxl), "container");
    assert_eq!(from_extension("photo.JXL"), Some(Format::Jxl));
    assert!(caps(Format::Jxl).read);
    assert_eq!(caps(Format::Jxl).write, cfg!(feature = "jxl"));
    #[cfg(not(feature = "jxl"))]
    assert!(matches!(encode(&decode(LOSSLESS).unwrap(), Format::Jxl, &EncodeOptions::default()), Err(CodecError::Unsupported { .. })));
}

#[test]
fn sixteen_bit_lossless_is_exact() {
    let img = decode(LOSSLESS).unwrap();
    assert_eq!((img.width(), img.height(), img.layout(), img.sample_type()), (19, 13, ChannelLayout::Rgb, SampleType::U16));
    let got: Vec<u16> = img.data().as_chunks::<2>().0.iter().map(|b| u16::from_ne_bytes(*b)).collect();
    let want: Vec<u16> = (0..13u32).flat_map(|y| (0..19u32).flat_map(move |x| [x * 3000 + y, y * 5000 + x, x * y * 251])).map(|v| v as u16).collect();
    assert_eq!(got, want);
    assert!(img.icc.is_some(), "the colour space is described");
    assert!(img.warnings.is_empty());
}

#[test]
fn orientation_is_applied_once() {
    for keep_orientation in [false, true] {
        let img = decode_with(ROTATED, &DecodeOptions { keep_orientation, ..Default::default() }).unwrap();
        assert_eq!((img.width(), img.height(), img.sample_type()), (32, 48, SampleType::U8));
        let px = |x: usize, y: usize| &img.data()[(y * 32 + x) * 3..][..3];
        assert!(px(24, 6)[0] > 180 && px(24, 6)[2] < 80, "red is now top right: {:?}", px(24, 6));
        assert!(px(6, 6)[2] > 150 && px(6, 6)[0] < 80, "blue top left: {:?}", px(6, 6));
        assert_eq!(exif_orientation(img.meta.exif.as_deref().unwrap()), 1);
    }
}

#[test]
fn limits_are_checked_before_decoding() {
    let limits = Limits { max_width: 10, ..Default::default() };
    assert!(matches!(decode_with(LOSSLESS, &DecodeOptions { limits, ..Default::default() }), Err(CodecError::LimitExceeded(_))));
}

/// Size, metadata and colour survive a save, at the default quality and lossless.
#[cfg(feature = "jxl")]
#[test]
fn jxl_round_trips_pixels_and_metadata() {
    use photocraft_codecs::{ChannelLayout, EncodeOptions, Image, Metadata, read_metadata};
    let (w, h) = (48u32, 32u32);
    let exif = b"II*\0\x08\0\0\0\x01\0\x0f\x01\x02\0\x04\0\0\0Cam\0\0\0\0\0".to_vec();
    let meta = Metadata { exif: Some(exif.clone()), xmp: Some("<x:xmpmeta>hi</x:xmpmeta>".into()), ..Default::default() };
    for layout in [ChannelLayout::Gray, ChannelLayout::GrayA, ChannelLayout::Rgb, ChannelLayout::Rgba] {
        let n = layout.channels();
        let px: Vec<u8> = (0..w * h).flat_map(|i| (0..n as u32).map(move |c| ((i % w) * 4 + (i / w) * 2 + c * 9) as u8)).collect();
        let img = Image::from_u8(w, h, layout, px.clone()).unwrap().with_meta(meta.clone());
        let exact = decode(&encode(&img, Format::Jxl, &EncodeOptions { jxl_quality: 100, ..Default::default() }).unwrap()).unwrap();
        assert_eq!((exact.dimensions(), exact.layout()), ((w, h), layout));
        assert_eq!(exact.data(), &px[..], "{layout:?}");
        let bytes = encode(&img, Format::Jxl, &EncodeOptions::default()).unwrap();
        assert_eq!(decode(&bytes).unwrap().meta.xmp, meta.xmp);
        let m = read_metadata(&bytes).unwrap();
        assert_eq!((m.exif, m.xmp), (Some(exif.clone()), meta.xmp.clone()));
        let bare = encode(&img, Format::Jxl, &EncodeOptions { embed_metadata: false, ..Default::default() }).unwrap();
        assert!(read_metadata(&bare).is_none());
    }
    let deep: Vec<u16> = (0..w * h * 3).map(|i| (i * 13) as u16).collect();
    let img = Image::from_u16(w, h, ChannelLayout::Rgb, &deep).unwrap();
    let back = decode(&encode(&img, Format::Jxl, &EncodeOptions { jxl_quality: 100, ..Default::default() }).unwrap()).unwrap();
    assert_eq!(back.data(), img.data());
}
