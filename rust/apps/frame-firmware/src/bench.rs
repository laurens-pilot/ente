use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::Result;
use ente_core::crypto::{Key, stream};
use ente_frame::PanelProfile;
use ente_frame::image::{Oriented, RowSource, decode_jpeg, decode_original, render};
use ente_frame::panel::Frame;
use log::{error, info};

use crate::board::Board;
use crate::memory::Memory;

const ORIGINAL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bench-original.jpg"));
const THUMBNAIL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bench-thumbnail.jpg"));
const DECRYPT_SAMPLE_BYTES: usize = 1024 * 1024;
const READ_BYTES: usize = 8 * 1024;

pub fn run(board: &mut Board, profile: &PanelProfile) {
    info!(
        "Bench: {} B 4032x3024 original, {} B thumbnail; {}",
        ORIGINAL.len(),
        THUMBNAIL.len(),
        Memory::now()
    );
    if let Err(failure) = thumbnail(profile) {
        error!("Bench thumbnail failed: {failure:#}");
    }
    if let Err(failure) = decrypt() {
        error!("Bench decrypt failed: {failure:#}");
    }
    if let Err(failure) = streamed_thumbnail(profile) {
        error!("Bench streamed thumbnail failed: {failure:#}");
    }
    match original(profile) {
        Ok(frame) => {
            let started = Memory::now();
            if let Err(failure) = board.panel.show(&frame.bytes) {
                error!("Bench panel update failed: {failure:#}");
            }
            info!("Bench panel: {}", Memory::now().peak_since(&started));
        }
        Err(failure) => error!("Bench original failed: {failure:#}"),
    }
    info!("Bench finished; {}", Memory::now());
}

fn thumbnail(profile: &PanelProfile) -> Result<()> {
    let start = Memory::now();
    let (image, decoded) = timed(|| decode_jpeg(THUMBNAIL));
    let image = image?;
    let (frame, rendered) = timed(|| render(&mut Oriented::new(&image), profile));
    let frame = frame?;
    info!(
        "Bench thumbnail {}x{}: decode {} ms, render {} ms, {} B frame; {}",
        image.width,
        image.height,
        decoded.as_millis(),
        rendered.as_millis(),
        frame.bytes.len(),
        Memory::now().peak_since(&start)
    );
    Ok(())
}

fn decrypt() -> Result<()> {
    let key = Key::generate();
    let mut encryptor = stream::Encryptor::new(&key);
    let header = *encryptor.header();
    let sample = &ORIGINAL[..DECRYPT_SAMPLE_BYTES.min(ORIGINAL.len())];
    let ciphertext = encryptor.push(sample, true)?;
    let start = Memory::now();
    let (outcome, elapsed) = timed(|| -> Result<usize> {
        let mut reader = stream::UnverifiedReader::new(&header, &key, &ciphertext[..]);
        let mut buffer = vec![0; READ_BYTES];
        let mut total = 0;
        loop {
            match reader.read(&mut buffer)? {
                0 => break,
                count => total += count,
            }
        }
        reader.finish()?;
        Ok(total)
    });
    let total = outcome?;
    let rate = total as f64 / elapsed.as_secs_f64().max(1e-6);
    info!(
        "Bench decrypt: {total} B in {} ms ({:.2} MB/s, about {} ms for the {} B original); {}",
        elapsed.as_millis(),
        rate / 1e6,
        (ORIGINAL.len() as f64 / rate * 1e3) as u64,
        ORIGINAL.len(),
        Memory::now().peak_since(&start)
    );
    Ok(())
}

fn streamed_thumbnail(profile: &PanelProfile) -> Result<()> {
    let key = Key::generate();
    let mut encryptor = stream::Encryptor::new(&key);
    let header = *encryptor.header();
    let ciphertext = encryptor.push(THUMBNAIL, true)?;
    let start = Memory::now();
    let (canvas, elapsed) = timed(|| -> Result<_> {
        let mut reader = stream::UnverifiedReader::new(&header, &key, &ciphertext[..]);
        let canvas = decode_original(&mut reader, profile.width, profile.height)?;
        reader.finish()?;
        Ok(canvas)
    });
    let canvas = canvas?;
    info!(
        "Bench streamed thumbnail through the original path: decrypt and decode to {}x{} in {} ms; {}",
        canvas.width(),
        canvas.height(),
        elapsed.as_millis(),
        Memory::now().peak_since(&start)
    );
    Ok(())
}

fn original(profile: &PanelProfile) -> Result<Frame> {
    let start = Memory::now();
    let (canvas, decoded) =
        timed(|| decode_original(&mut &ORIGINAL[..], profile.width, profile.height));
    let mut canvas = canvas?;
    let decode_peak = Memory::now().peak_since(&start);
    let (frame, rendered) = timed(|| render(&mut canvas, profile));
    let frame = frame?;
    let (width, height) = canvas.source_size();
    info!(
        "Bench original {width}x{height} -> {}x{} canvas: decode {} ms ({decode_peak}), render {} ms; {}",
        canvas.width(),
        canvas.height(),
        decoded.as_millis(),
        rendered.as_millis(),
        Memory::now().peak_since(&start)
    );
    Ok(frame)
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let started = Instant::now();
    let value = work();
    (value, started.elapsed())
}
