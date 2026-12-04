#![cfg(test)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use ente_core::crypto::{Key, stream};
use ente_frame::{
    Panel,
    image::{RowSource, decode_original, render},
};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

#[expect(
    unsafe_code,
    reason = "A global allocator must implement the unsafe GlobalAlloc trait; it forwards to System"
)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            let now = CURRENT.fetch_add(layout.size(), Ordering::SeqCst) + layout.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        CURRENT.fetch_sub(layout.size(), Ordering::SeqCst);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

static SERIAL: Mutex<()> = Mutex::new(());

const ORIGINAL_BUDGET: usize = 4608 * 1024;

fn reset_peak() -> usize {
    let now = CURRENT.load(Ordering::SeqCst);
    PEAK.store(now, Ordering::SeqCst);
    now
}

fn thumbnail(width: u16, height: u16) -> Vec<u8> {
    let rgb: Vec<u8> = (0..u32::from(width) * u32::from(height))
        .flat_map(|index| {
            let (x, y) = (index % u32::from(width), index / u32::from(width));
            [(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]
        })
        .collect();
    let mut bytes = Vec::new();
    Encoder::new(&mut bytes, 50)
        .encode(&rgb, width, height, ColorType::Rgb)
        .unwrap();
    bytes
}

#[test]
fn rendering_a_thumbnail_on_the_13in3_panel_stays_within_the_device_budget() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let profile = Panel::Spectra6In13_3.profile();
    let jpeg = thumbnail(720, 960);

    let before_decode = reset_peak();
    let mut canvas = decode_original(&mut &jpeg[..], profile.width, profile.height).unwrap();
    let decode_peak = PEAK.load(Ordering::SeqCst) - before_decode;
    let canvas_bytes = CURRENT.load(Ordering::SeqCst) - before_decode;

    let before_render = reset_peak();
    let frame = render(&mut canvas, &profile).unwrap();
    let render_peak = PEAK.load(Ordering::SeqCst) - before_render;
    let working = render_peak - frame.bytes.capacity();

    println!(
        "canvas {canvas_bytes} B, decode peak {decode_peak} B, frame {} B, render working set {working} B",
        frame.bytes.capacity()
    );
    assert_eq!((canvas.width(), canvas.height()), (720, 960));
    assert_eq!(canvas_bytes, 720 * 960 * 3 / 2);
    assert!(decode_peak < canvas_bytes + 256 * 1024, "{decode_peak}");
    assert!(working < 512 * 1024, "{working}");
}

fn rotated_original(width: u16, height: u16) -> Vec<u8> {
    let rgb: Vec<u8> = (0..u32::from(width) * u32::from(height))
        .flat_map(|index| {
            let (x, y) = (index % u32::from(width), index / u32::from(width));
            [
                (x * 7 % 256) as u8,
                (y * 5 % 256) as u8,
                ((x ^ y) % 256) as u8,
            ]
        })
        .collect();
    let mut jpeg = Vec::new();
    let mut encoder = Encoder::new(&mut jpeg, 90);
    encoder.set_sampling_factor(SamplingFactor::R_4_2_0);
    encoder.encode(&rgb, width, height, ColorType::Rgb).unwrap();
    let mut exif =
        b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0".to_vec();
    let mut segment = vec![0xFF, 0xE1];
    segment.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    segment.append(&mut exif);
    jpeg.splice(2..2, segment);
    jpeg
}

#[test]
fn decoding_a_12_megapixel_original_stays_within_the_device_budget() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let profile = Panel::Spectra6In13_3.profile();
    let jpeg = rotated_original(4032, 3024);

    let before_decode = reset_peak();
    let mut canvas = decode_original(&mut &jpeg[..], profile.width, profile.height).unwrap();
    let decode_peak = PEAK.load(Ordering::SeqCst) - before_decode;
    let canvas_bytes = CURRENT.load(Ordering::SeqCst) - before_decode;

    let before_render = reset_peak();
    let frame = render(&mut canvas, &profile).unwrap();
    let render_peak = PEAK.load(Ordering::SeqCst) - before_render;

    let overall = decode_peak.max(canvas_bytes + render_peak);
    println!(
        "{} B JPEG: canvas {canvas_bytes} B, decode peak {decode_peak} B, render peak {render_peak} B incl. {} B frame, overall {overall} B",
        jpeg.len(),
        frame.bytes.len()
    );
    assert_eq!((canvas.width(), canvas.height()), (1200, 1600));
    assert_eq!(canvas.source_size(), (3024, 4032));
    assert_eq!(canvas_bytes, 1200 * 1600 * 3 / 2);
    assert!(decode_peak < canvas_bytes + 256 * 1024, "{decode_peak}");
    assert!(
        decode_peak + render_peak < ORIGINAL_BUDGET,
        "{decode_peak} + {render_peak}"
    );
}

#[test]
fn streaming_decryption_of_a_multi_chunk_original_stays_small() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let key = Key::generate();
    let plaintext: Vec<u8> = (0..stream::ENCRYPTION_CHUNK_SIZE + 1_000_000)
        .map(|index| (index % 253) as u8)
        .collect();
    let mut ciphertext = Vec::new();
    let header = stream::encrypt_file(&mut &plaintext[..], &mut ciphertext, &key).unwrap();
    assert!(ciphertext.len() > stream::DECRYPTION_CHUNK_SIZE);

    let before = reset_peak();
    let matched = stream::with_unverified_plaintext(
        &header,
        &key,
        &ciphertext[..],
        |reader| -> Result<usize, ente_core::crypto::Error> {
            let mut buffer = [0u8; 4096];
            let mut matched = 0;
            loop {
                let count = reader.read(&mut buffer)?;
                if count == 0 {
                    return Ok(matched);
                }
                assert_eq!(&buffer[..count], &plaintext[matched..matched + count]);
                matched += count;
            }
        },
    )
    .unwrap();
    let peak = PEAK.load(Ordering::SeqCst) - before;

    println!("streamed {matched} B through a {peak} B peak");
    assert_eq!(matched, plaintext.len());
    assert!(peak < 64 * 1024, "{peak}");
}

#[cfg(feature = "heic")]
#[test]
fn decoding_a_heic_original_stays_within_the_device_budget() {
    let _serial = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let profile = Panel::Spectra6In13_3.profile();
    let heic = include_bytes!("fixtures/apple-grid-1024.heic");

    let before_decode = reset_peak();
    let mut image = ente_frame::image::decode_heic(heic, profile.width, profile.height).unwrap();
    let decode_peak = PEAK.load(Ordering::SeqCst) - before_decode;
    let image_bytes = CURRENT.load(Ordering::SeqCst) - before_decode;

    let before_render = reset_peak();
    let frame = render(&mut image, &profile).unwrap();
    let render_peak = PEAK.load(Ordering::SeqCst) - before_render;

    println!(
        "{} B HEIC: image {image_bytes} B, decode peak {decode_peak} B, render peak {render_peak} B incl. {} B frame",
        heic.len(),
        frame.bytes.len()
    );
    assert_eq!((image.width(), image.height()), (1024, 1024));
    assert_eq!(image.source_size(), (1024, 1024));
    assert!(
        image_bytes.abs_diff(1024 * 1024 * 3) < 64 * 1024,
        "{image_bytes}"
    );
    assert!(decode_peak < image_bytes + 1024 * 1024, "{decode_peak}");
    assert!(
        image_bytes + render_peak < ORIGINAL_BUDGET,
        "{image_bytes} + {render_peak}"
    );
}
