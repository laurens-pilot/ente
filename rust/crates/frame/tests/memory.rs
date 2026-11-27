#![cfg(test)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering},
};

use ente_frame::{
    Panel,
    image::{Oriented, decode_jpeg, render},
};
use jpeg_encoder::{ColorType, Encoder};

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
fn rendering_a_13in3_frame_stays_within_the_device_budget() {
    let profile = Panel::Spectra6In13_3.profile();
    let jpeg = thumbnail(720, 960);

    let before_decode = reset_peak();
    let image = decode_jpeg(&jpeg).unwrap();
    let decode_peak = PEAK.load(Ordering::SeqCst) - before_decode;
    let decoded = image.pixels.capacity();

    let before_render = reset_peak();
    let frame = render(&mut Oriented::new(&image), &profile).unwrap();
    let render_peak = PEAK.load(Ordering::SeqCst) - before_render;
    let working = render_peak - frame.bytes.capacity();

    println!(
        "decoded source {decoded} B, decode peak {decode_peak} B, frame {} B, render working set {working} B",
        frame.bytes.capacity()
    );
    assert_eq!(decoded, 720 * 960 * 3);
    assert!(decode_peak < decoded + 1024 * 1024, "{decode_peak}");
    assert!(working < 512 * 1024, "{working}");
}
