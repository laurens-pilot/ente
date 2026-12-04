use std::f64::consts::PI;

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use super::*;
use crate::image::{ExifOrientation, RowSource};

#[derive(Clone, Copy, Debug)]
enum Layout {
    Colour(SamplingFactor),
    Grey,
}

const LAYOUTS: [Layout; 4] = [
    Layout::Colour(SamplingFactor::R_4_2_0),
    Layout::Colour(SamplingFactor::R_4_2_2),
    Layout::Colour(SamplingFactor::R_4_4_4),
    Layout::Grey,
];

fn texture(x: u32, y: u32) -> [u8; 3] {
    let (x, y) = (f64::from(x), f64::from(y));
    let wave =
        |period: f64, along: f64, across: f64| ((along * x + across * y) * 2.0 * PI / period).sin();
    let luma = 128.0 + 70.0 * wave(23.0, 1.0, 0.6);
    let red = 40.0 * wave(160.0, 1.0, -0.3);
    let blue = 40.0 * wave(210.0, 0.5, 1.0);
    [
        luma + 1.402 * red,
        luma - 0.344 * blue - 0.714 * red,
        luma + 1.772 * blue,
    ]
    .map(|value| value.clamp(0.0, 255.0) as u8)
}

fn encode(
    width: u32,
    height: u32,
    layout: Layout,
    configure: impl FnOnce(&mut Encoder<&mut Vec<u8>>),
) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            rgb.extend_from_slice(&texture(x, y));
        }
    }
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 92);
    let colour = match layout {
        Layout::Colour(sampling) => {
            encoder.set_sampling_factor(sampling);
            ColorType::Rgb
        }
        Layout::Grey => {
            rgb = rgb.chunks(3).map(|pixel| pixel[1]).collect();
            ColorType::Luma
        }
    };
    configure(&mut encoder);
    encoder
        .encode(&rgb, width as u16, height as u16, colour)
        .unwrap();
    bytes
}

fn decode(bytes: &[u8], width: u32, height: u32) -> Result<Canvas, ImageError> {
    decode_original(&mut &bytes[..], width, height)
}

fn pixels(source: &mut dyn RowSource) -> Vec<u8> {
    let (width, height) = (source.width(), source.height());
    let mut rgb = vec![0; (width * height * 3) as usize];
    for (y, row) in rgb.chunks_mut((width * 3) as usize).enumerate() {
        source.read_row(y as u32, 0, row).unwrap();
    }
    rgb
}

fn reference(bytes: &[u8], reduction: u32) -> (u32, u32, Vec<u8>) {
    let mut decoder = JpegDecoder::new_with_options(
        ZCursor::new(bytes),
        DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB),
    );
    let full = decoder.decode().unwrap();
    let info = decoder.info().unwrap();
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    let (out_width, out_height) = (width / reduction, height / reduction);
    let mut out = Vec::with_capacity((out_width * out_height * 3) as usize);
    for y in 0..out_height {
        for x in 0..out_width {
            for channel in 0..3 {
                let mut sum = 0u32;
                for dy in 0..reduction {
                    for dx in 0..reduction {
                        let index = ((y * reduction + dy) * width + x * reduction + dx) * 3;
                        sum += u32::from(full[index as usize + channel]);
                    }
                }
                out.push(((sum + reduction * reduction / 2) / (reduction * reduction)) as u8);
            }
        }
    }
    (out_width, out_height, out)
}

fn with_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
    let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01".to_vec();
    tiff.extend_from_slice(&0x0112u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&orientation.to_be_bytes());
    tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    let mut segment = b"Exif\0\0".to_vec();
    segment.extend_from_slice(&tiff);
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xff, 0xe1]);
    out.extend_from_slice(&((segment.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&segment);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn oriented(pixels: &[u8], width: u32, height: u32, orientation: ExifOrientation) -> Vec<u8> {
    let (out_width, out_height) = if orientation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    };
    let mut out = Vec::with_capacity(pixels.len());
    for y in 0..out_height {
        for x in 0..out_width {
            let (stored_x, stored_y) = match orientation {
                ExifOrientation::Normal => (x, y),
                ExifOrientation::FlipHorizontal => (width - 1 - x, y),
                ExifOrientation::Rotate180 => (width - 1 - x, height - 1 - y),
                ExifOrientation::FlipVertical => (x, height - 1 - y),
                ExifOrientation::Transpose => (y, x),
                ExifOrientation::Rotate90 => (y, height - 1 - x),
                ExifOrientation::Transverse => (width - 1 - y, height - 1 - x),
                ExifOrientation::Rotate270 => (width - 1 - y, x),
            };
            let index = ((stored_y * width + stored_x) * 3) as usize;
            out.extend_from_slice(&pixels[index..index + 3]);
        }
    }
    out
}

fn psnr(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let error: f64 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum::<f64>()
        / a.len() as f64;
    10.0 * (255.0 * 255.0 / error.max(1e-9)).log10()
}

#[test]
fn every_dct_scale_matches_a_downscaled_full_decode() {
    let mut failures = Vec::new();
    for layout in LAYOUTS {
        let bytes = encode(320, 240, layout, |_| {});
        for (reduction, minimum) in [(1, 45.0), (2, 40.0), (4, 33.0), (8, 35.0)] {
            let (width, height, expected) = reference(&bytes, reduction);
            let mut canvas = decode(&bytes, width, height).unwrap();
            assert_eq!((canvas.width(), canvas.height()), (width, height));
            assert_eq!(canvas.source_size(), (320, 240));
            let quality = psnr(&pixels(&mut canvas), &expected);
            println!("{layout:?} 1/{reduction}: {quality:.1} dB");
            if quality < minimum {
                failures.push(format!("{layout:?} 1/{reduction}: {quality:.1} dB"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn area_averages_to_arbitrary_cover_crops() {
    let bytes = encode(400, 300, Layout::Colour(SamplingFactor::R_4_2_0), |_| {});
    let (_, _, full) = reference(&bytes, 1);
    let mut canvas = decode(&bytes, 120, 160).unwrap();
    assert_eq!((canvas.width(), canvas.height()), (120, 160));
    let decoded = pixels(&mut canvas);
    let centre = |x: u32, y: u32| {
        let source_x = 200.0 - 112.5 + (f64::from(x) + 0.5) * 225.0 / 120.0;
        let source_y = (f64::from(y) + 0.5) * 300.0 / 160.0;
        let index = (source_y as usize * 400 + source_x as usize) * 3;
        &full[index..index + 3]
    };
    let mut error = 0.0;
    for y in 0..160 {
        for x in 0..120 {
            let index = ((y * 120 + x) * 3) as usize;
            for (channel, &value) in centre(x, y).iter().enumerate() {
                error += (f64::from(decoded[index + channel]) - f64::from(value)).abs();
            }
        }
    }
    let mean = error / f64::from(120 * 160 * 3);
    assert!(mean < 12.0, "{mean}");
}

#[test]
fn restart_intervals_decode_identically() {
    for layout in LAYOUTS {
        let plain = encode(96, 80, layout, |_| {});
        let expected = pixels(&mut decode(&plain, 48, 40).unwrap());
        for interval in [1, 3, 7] {
            let restarted = encode(96, 80, layout, |encoder| {
                encoder.set_restart_interval(interval)
            });
            assert_ne!(restarted, plain);
            assert_eq!(pixels(&mut decode(&restarted, 48, 40).unwrap()), expected);
        }
    }
}

#[test]
fn applies_every_exif_orientation_while_writing() {
    let bytes = encode(64, 32, Layout::Colour(SamplingFactor::R_4_2_0), |_| {});
    let upright = pixels(&mut decode(&bytes, 64, 32).unwrap());
    for tag in 1..=8u16 {
        let orientation = ExifOrientation::from_tag(tag).unwrap();
        let (width, height) = if orientation.swaps_axes() {
            (32, 64)
        } else {
            (64, 32)
        };
        let mut canvas = decode(&with_orientation(&bytes, tag), width, height).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (width, height), "{tag}");
        assert_eq!(canvas.source_size(), (width, height), "{tag}");
        let expected = oriented(&upright, 64, 32, orientation);
        assert_eq!(pixels(&mut canvas), expected, "orientation {tag}");
    }
}

#[test]
fn small_originals_keep_their_own_resolution() {
    let bytes = encode(90, 60, Layout::Colour(SamplingFactor::R_4_2_0), |_| {});
    let canvas = decode(&bytes, 1200, 1600).unwrap();
    assert_eq!((canvas.width(), canvas.height()), (45, 60));
}

#[test]
fn rejects_progressive_and_foreign_formats() {
    let progressive = encode(64, 64, Layout::Colour(SamplingFactor::R_4_2_0), |encoder| {
        encoder.set_progressive(true);
    });
    assert!(matches!(
        decode(&progressive, 32, 32),
        Err(ImageError::Jpeg(JpegError::Progressive))
    ));
    for foreign in [
        &b"\x89PNG\r\n\x1a\n"[..],
        b"PK\x03\x04\x14\0",
        b"\0\0\0\x18ftypheic",
    ] {
        assert!(matches!(
            decode(foreign, 32, 32),
            Err(ImageError::Jpeg(JpegError::NotJpeg))
        ));
    }
    assert!(decode(b"", 32, 32).is_err());
}

#[test]
fn rejects_oversized_and_high_precision_frames() {
    let bytes = encode(16, 16, Layout::Grey, |_| {});
    let frame = bytes
        .windows(2)
        .position(|pair| pair == [0xFF, 0xC0])
        .unwrap();
    let mut huge = bytes.clone();
    huge[frame + 5..frame + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
    assert!(matches!(
        decode(&huge, 32, 32),
        Err(ImageError::Jpeg(JpegError::TooLarge { .. }))
    ));
    let mut precise = bytes;
    precise[frame + 4] = 12;
    assert!(matches!(
        decode(&precise, 32, 32),
        Err(ImageError::Jpeg(JpegError::Unsupported(_)))
    ));
}

#[test]
fn truncated_inputs_fail_without_panicking() {
    let bytes = encode(
        128,
        96,
        Layout::Colour(SamplingFactor::R_4_2_0),
        |encoder| {
            encoder.set_restart_interval(4);
        },
    );
    let scan_end = bytes.len() - 64;
    for length in (0..scan_end).step_by(37) {
        assert!(decode(&bytes[..length], 64, 48).is_err(), "{length}");
    }
}

#[test]
fn mutated_inputs_never_panic() {
    let bytes = encode(64, 48, Layout::Colour(SamplingFactor::R_4_2_0), |encoder| {
        encoder.set_restart_interval(2);
    });
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..4000 {
        let mut mutated = bytes.clone();
        for _ in 0..1 + next() % 4 {
            let position = (next() % mutated.len() as u64) as usize;
            mutated[position] = next() as u8;
        }
        let _ = decode(&mutated, 40, 30);
    }
}
