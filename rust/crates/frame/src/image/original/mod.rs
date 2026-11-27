mod canvas;
mod entropy;
mod idct;
mod markers;
mod zigzag;

use std::io::Read;

pub use canvas::Canvas;

use super::{ImageError, centre_crop, resample::Span};
use canvas::{CanvasBuilder, Layout, PlaneGeometry};
use markers::{Frame, Input};

pub const MAX_ORIGINAL_DIMENSION: u32 = 16_384;
pub const MAX_ORIGINAL_PIXELS: u64 = 64 * 1024 * 1024;

const REDUCTIONS: [u32; 4] = [8, 4, 2, 1];

#[derive(Debug, thiserror::Error)]
pub enum JpegError {
    #[error("the data is not a JPEG")]
    NotJpeg,
    #[error("progressive JPEGs are not supported")]
    Progressive,
    #[error("unsupported JPEG: {0}")]
    Unsupported(&'static str),
    #[error("malformed JPEG: {0}")]
    Malformed(&'static str),
    #[error("the JPEG ends early")]
    Truncated,
    #[error("a {width}x{height} JPEG exceeds the original decode limit")]
    TooLarge { width: u32, height: u32 },
    #[error("reading the JPEG failed: {0}")]
    Read(#[from] std::io::Error),
}

pub fn decode_original(
    reader: &mut dyn Read,
    width: u32,
    height: u32,
) -> Result<Canvas, ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
    }
    let mut input = Input::new(reader);
    let frame = markers::read_header(&mut input)?;
    let (scale, layout, planes) = plan(&frame, width, height);
    let mut builder = CanvasBuilder::new(layout, &planes);
    entropy::decode_scan(&mut input, &frame, scale as usize, &mut builder)?;
    Ok(builder.finish())
}

fn plan(frame: &Frame, width: u32, height: u32) -> (u32, Layout, Vec<PlaneGeometry>) {
    let swaps = frame.orientation.swaps_axes();
    let (source_width, source_height) = if swaps {
        (frame.height, frame.width)
    } else {
        (frame.width, frame.height)
    };
    let (x, y) = centre_crop(source_width, source_height, width, height);
    let reduction = REDUCTIONS
        .into_iter()
        .find(|&reduction| {
            x.length / f64::from(reduction) >= f64::from(width)
                && y.length / f64::from(reduction) >= f64::from(height)
        })
        .unwrap_or(1);
    let (width, height) = if x.length < f64::from(width) || y.length < f64::from(height) {
        (
            (x.length.round() as u32).clamp(1, width),
            (y.length.round() as u32).clamp(1, height),
        )
    } else {
        (width, height)
    };
    let scale = 8 / reduction;
    let shrink = |span: Span, factor: f64| Span {
        start: span.start * factor / f64::from(reduction),
        length: span.length * factor / f64::from(reduction),
    };
    let (stored_x, stored_y) = if swaps { (y, x) } else { (x, y) };
    let (max_horizontal, max_vertical) = (
        f64::from(frame.max_horizontal()),
        f64::from(frame.max_vertical()),
    );
    let planes = frame
        .components
        .iter()
        .enumerate()
        .map(|(index, component)| {
            let (scaled_width, scaled_height) = frame.scaled_size(index, scale);
            let (plane_width, plane_height) = if index == 0 {
                (width, height)
            } else {
                (width.div_ceil(2), height.div_ceil(2))
            };
            PlaneGeometry {
                scaled_width,
                scaled_height,
                crop: (
                    shrink(stored_x, f64::from(component.horizontal) / max_horizontal),
                    shrink(stored_y, f64::from(component.vertical) / max_vertical),
                ),
                plane_width,
                plane_height,
            }
        })
        .collect();
    let layout = Layout {
        source_width,
        source_height,
        width,
        height,
        orientation: frame.orientation,
    };
    (scale, layout, planes)
}

#[cfg(test)]
mod tests;
