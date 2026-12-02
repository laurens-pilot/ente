use std::io::Read;

use heic_decoder::{
    BoundedDecodeError, BoundedDecodeOptions, BoundedInput, BoundedRgbImage, decode_bounded_tiny,
};

use super::{ImageError, RowSource};
use crate::library::MAX_HEIC_BYTES;

const DECODE_MEMORY_BYTES: usize = 6656 * 1024;
const SMALLEST_SIDE: u32 = 640;

pub struct HeicImage {
    image: BoundedRgbImage,
}

impl HeicImage {
    pub fn source_size(&self) -> (u32, u32) {
        self.image.original_dimensions
    }
}

impl RowSource for HeicImage {
    fn width(&self) -> u32 {
        self.image.image.width
    }

    fn height(&self) -> u32 {
        self.image.image.height
    }

    fn read_row(&mut self, y: u32, x_start: u32, rgb: &mut [u8]) -> Result<(), ImageError> {
        let count = rgb.len() / 3;
        if y >= self.height() || x_start as usize + count > self.width() as usize {
            return Err(ImageError::RowOutOfBounds);
        }
        let start = (y as usize * self.width() as usize + x_start as usize) * 3;
        rgb.copy_from_slice(&self.image.image.pixels[start..start + rgb.len()]);
        Ok(())
    }
}

pub fn decode_heic(
    reader: &mut dyn Read,
    size: u64,
    width: u32,
    height: u32,
) -> Result<HeicImage, ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
    }
    let bytes = read_exactly(reader, size)?;
    let budget = DECODE_MEMORY_BYTES.saturating_sub(bytes.len());
    let mut max_side = width.max(height);
    loop {
        let options = BoundedDecodeOptions {
            max_side,
            max_memory_bytes: budget,
        };
        match decode_bounded_tiny(BoundedInput::Bytes(&bytes), options) {
            Ok(image) => return Ok(HeicImage { image }),
            Err(BoundedDecodeError::MemoryBudgetExceeded { .. }) if max_side > SMALLEST_SIDE => {
                max_side = (max_side * 4 / 5).max(SMALLEST_SIDE);
            }
            Err(error) => return Err(ImageError::Decode(error.to_string())),
        }
    }
}

fn read_exactly(reader: &mut dyn Read, size: u64) -> Result<Vec<u8>, ImageError> {
    let length = usize::try_from(size)
        .ok()
        .filter(|&length| length <= MAX_HEIC_BYTES)
        .ok_or(ImageError::Decode(format!(
            "a {size} B HEIC exceeds the original decode limit"
        )))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length + 1)
        .map_err(|_| ImageError::Decode("not enough memory for the HEIC".into()))?;
    reader
        .take(length as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| ImageError::Decode(format!("reading the HEIC failed: {error}")))?;
    if bytes.len() != length {
        return Err(ImageError::Decode(format!(
            "the HEIC is {} B, its metadata says {length} B",
            bytes.len()
        )));
    }
    Ok(bytes)
}
