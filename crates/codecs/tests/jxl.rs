//! JPEG XL decoding. The fixtures are synthetic pictures encoded by libjxl's `cjxl`:
//! `rgb16-lossless.jxl` (bare codestream, 19x13, a formula) and `rgb8-lossy-rotated.jxl`
//! (container; a 48x32 photo whose EXIF says "turn 90 degrees clockwise": blue, top-left quarter red).

use photocraft_codecs::*;

const LOSSLESS: &[u8] = include_bytes!("fixtures/rgb16-lossless.jxl");
const ROTATED: &[u8] = include_bytes!("fixtures/rgb8-lossy-rotated.jxl");

#[test]
fn jxl_is_detected_and_read_only() {
    assert_eq!(detect(LOSSLESS), Some(Format::Jxl), "bare codestream");
    assert_eq!(detect(ROTATED), Some(Format::Jxl), "container");
    assert_eq!(from_extension("photo.JXL"), Some(Format::Jxl));
    assert!(caps(Format::Jxl).read && !caps(Format::Jxl).write);
    let img = decode(LOSSLESS).unwrap();
    assert!(matches!(encode(&img, Format::Jxl, &EncodeOptions::default()), Err(CodecError::Unsupported { .. })));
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
