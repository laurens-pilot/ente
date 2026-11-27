use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use jpeg_encoder::{ColorType, Encoder, SamplingFactor};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;

const WIFI_VARIABLES: [&str; 2] = ["FRAME_WIFI_SSID", "FRAME_WIFI_PASSWORD"];

const FORWARDED_VARIABLES: [&str; 2] = ["FRAME_ROTATION", "FRAME_ORIGINALS"];

const BENCH_PHOTO: &str = "../../../infra/ml/playground/data/singapore.jpg";
const BENCH_ORIGINAL_SIZE: (usize, usize) = (4032, 3024);
const BENCH_ORIGINAL_QUALITY: u8 = 86;
const BENCH_THUMBNAIL_LONG_SIDE: usize = 720;
const BENCH_THUMBNAIL_QUALITY: u8 = 50;
const EXIF_ROTATE_90: &[u8] =
    b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";

fn main() {
    embuild::espidf::sysenv::output();
    forward_wifi_credentials();
    forward_build_options();
    if env::var_os("CARGO_FEATURE_BENCH").is_some()
        && let Err(failure) = generate_bench_images()
    {
        panic!("generating the bench images failed: {failure}");
    }
}

struct Rgb {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

fn generate_bench_images() -> Result<(), Box<dyn Error>> {
    let source = Path::new(BENCH_PHOTO);
    println!("cargo:rerun-if-changed={}", source.display());
    let mut decoder = JpegDecoder::new(ZCursor::new(fs::read(source)?));
    let pixels = decoder.decode()?;
    let info = decoder.info().ok_or("the bench photo has no header")?;
    let photo = Rgb {
        width: usize::from(info.width),
        height: usize::from(info.height),
        pixels,
    };
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let (width, height) = BENCH_ORIGINAL_SIZE;
    let original = mirrored(&photo, width, height);
    let mut jpeg = encode(&original, BENCH_ORIGINAL_QUALITY, SamplingFactor::R_4_2_0)?;
    let mut segment = vec![0xFF, 0xE1];
    segment.extend_from_slice(&u16::try_from(EXIF_ROTATE_90.len() + 2)?.to_be_bytes());
    segment.extend_from_slice(EXIF_ROTATE_90);
    jpeg.splice(2..2, segment);
    fs::write(out.join("bench-original.jpg"), jpeg)?;
    let thumbnail = shrunk(&photo, BENCH_THUMBNAIL_LONG_SIDE);
    fs::write(
        out.join("bench-thumbnail.jpg"),
        encode(&thumbnail, BENCH_THUMBNAIL_QUALITY, SamplingFactor::R_4_2_0)?,
    )?;
    Ok(())
}

fn mirrored(photo: &Rgb, width: usize, height: usize) -> Rgb {
    let fold = |position: usize, length: usize| {
        let folded = position % (2 * length);
        if folded < length {
            folded
        } else {
            2 * length - 1 - folded
        }
    };
    let mut pixels = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let row = fold(y, photo.height) * photo.width;
        for x in 0..width {
            let index = (row + fold(x, photo.width)) * 3;
            pixels.extend_from_slice(&photo.pixels[index..index + 3]);
        }
    }
    Rgb {
        width,
        height,
        pixels,
    }
}

fn shrunk(photo: &Rgb, long_side: usize) -> Rgb {
    let longest = photo.width.max(photo.height);
    let width = photo.width * long_side / longest;
    let height = photo.height * long_side / longest;
    let mut pixels = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        let rows = y * photo.height / height
            ..((y + 1) * photo.height / height).max(y * photo.height / height + 1);
        for x in 0..width {
            let columns = x * photo.width / width
                ..((x + 1) * photo.width / width).max(x * photo.width / width + 1);
            let count = rows.len() * columns.len();
            for channel in 0..3 {
                let sum: usize = rows
                    .clone()
                    .flat_map(|row| columns.clone().map(move |column| (row, column)))
                    .map(|(row, column)| {
                        usize::from(photo.pixels[(row * photo.width + column) * 3 + channel])
                    })
                    .sum();
                pixels.push(u8::try_from(sum / count).unwrap_or(u8::MAX));
            }
        }
    }
    Rgb {
        width,
        height,
        pixels,
    }
}

fn encode(image: &Rgb, quality: u8, sampling: SamplingFactor) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, quality);
    encoder.set_sampling_factor(sampling);
    encoder.encode(
        &image.pixels,
        u16::try_from(image.width)?,
        u16::try_from(image.height)?,
        ColorType::Rgb,
    )?;
    Ok(bytes)
}

fn forward_build_options() {
    for name in FORWARDED_VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = env::var(name) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}

fn forward_wifi_credentials() {
    for name in WIFI_VARIABLES {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let file_text = wifi_env_file().and_then(|path| {
        println!("cargo:rerun-if-changed={}", path.display());
        fs::read_to_string(path).ok()
    });
    for name in WIFI_VARIABLES {
        let value = env::var(name)
            .ok()
            .or_else(|| file_text.as_deref().and_then(|text| lookup(text, name)));
        if let Some(value) = value {
            println!("cargo:rustc-env={name}={value}");
        }
    }
}

fn wifi_env_file() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("HOME")?).join(".config/ente/frame/wifi.env"))
}

fn lookup(text: &str, name: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.strip_prefix("export ").unwrap_or(line))
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == name)
        .map(|(_, value)| unquote(value.trim()).to_owned())
}

fn unquote(value: &str) -> &str {
    ['"', '\'']
        .iter()
        .find_map(|quote| value.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(value)
}
