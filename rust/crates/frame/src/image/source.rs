use super::{ImageError, decode::DecodedImage};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExifOrientation {
    #[default]
    Normal,
    FlipHorizontal,
    Rotate180,
    FlipVertical,
    Transpose,
    Rotate90,
    Transverse,
    Rotate270,
}

impl ExifOrientation {
    pub fn from_tag(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::Normal,
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => return None,
        })
    }

    pub fn swaps_axes(self) -> bool {
        matches!(
            self,
            Self::Transpose | Self::Rotate90 | Self::Transverse | Self::Rotate270
        )
    }
}

pub trait RowSource {
    fn width(&self) -> u32;

    fn height(&self) -> u32;

    fn read_row(&mut self, y: u32, x_start: u32, rgb: &mut [u8]) -> Result<(), ImageError>;
}

pub struct Oriented<'a> {
    image: &'a DecodedImage,
}

impl<'a> Oriented<'a> {
    pub fn new(image: &'a DecodedImage) -> Self {
        Self { image }
    }

    fn stored(&self, x: u32, y: u32) -> (u32, u32) {
        let (w, h) = (self.image.width, self.image.height);
        match self.image.orientation {
            ExifOrientation::Normal => (x, y),
            ExifOrientation::FlipHorizontal => (w - 1 - x, y),
            ExifOrientation::Rotate180 => (w - 1 - x, h - 1 - y),
            ExifOrientation::FlipVertical => (x, h - 1 - y),
            ExifOrientation::Transpose => (y, x),
            ExifOrientation::Rotate90 => (y, h - 1 - x),
            ExifOrientation::Transverse => (w - 1 - y, h - 1 - x),
            ExifOrientation::Rotate270 => (w - 1 - y, x),
        }
    }
}

impl RowSource for Oriented<'_> {
    fn width(&self) -> u32 {
        if self.image.orientation.swaps_axes() {
            self.image.height
        } else {
            self.image.width
        }
    }

    fn height(&self) -> u32 {
        if self.image.orientation.swaps_axes() {
            self.image.width
        } else {
            self.image.height
        }
    }

    fn read_row(&mut self, y: u32, x_start: u32, rgb: &mut [u8]) -> Result<(), ImageError> {
        let count = (rgb.len() / 3) as u32;
        if y >= self.height() || x_start + count > self.width() {
            return Err(ImageError::RowOutOfBounds);
        }
        for (offset, pixel) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (sx, sy) = self.stored(x_start + offset as u32, y);
            let index = (sy as usize * self.image.width as usize + sx as usize) * 3;
            pixel.copy_from_slice(&self.image.pixels[index..index + 3]);
        }
        Ok(())
    }
}

pub struct Generated<F> {
    width: u32,
    height: u32,
    pixel: F,
}

impl<F: Fn(u32, u32) -> [u8; 3]> Generated<F> {
    pub fn new(width: u32, height: u32, pixel: F) -> Self {
        Self {
            width,
            height,
            pixel,
        }
    }
}

impl<F: Fn(u32, u32) -> [u8; 3]> RowSource for Generated<F> {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn read_row(&mut self, y: u32, x_start: u32, rgb: &mut [u8]) -> Result<(), ImageError> {
        for (offset, pixel) in rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *pixel = (self.pixel)(x_start + offset as u32, y);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(orientation: ExifOrientation) -> DecodedImage {
        let (width, height) = (3, 2);
        let pixels = (0..width * height)
            .flat_map(|index| [index as u8, 0, 0])
            .collect();
        DecodedImage {
            width,
            height,
            pixels,
            orientation,
        }
    }

    fn rows(orientation: ExifOrientation) -> Vec<Vec<u8>> {
        let image = image(orientation);
        let mut oriented = Oriented::new(&image);
        (0..oriented.height())
            .map(|y| {
                let mut row = vec![0; oriented.width() as usize * 3];
                oriented.read_row(y, 0, &mut row).unwrap();
                row.chunks(3).map(|pixel| pixel[0]).collect()
            })
            .collect()
    }

    #[test]
    fn applies_every_exif_orientation() {
        assert_eq!(rows(ExifOrientation::Normal), [[0, 1, 2], [3, 4, 5]]);
        assert_eq!(
            rows(ExifOrientation::FlipHorizontal),
            [[2, 1, 0], [5, 4, 3]]
        );
        assert_eq!(rows(ExifOrientation::Rotate180), [[5, 4, 3], [2, 1, 0]]);
        assert_eq!(rows(ExifOrientation::FlipVertical), [[3, 4, 5], [0, 1, 2]]);
        assert_eq!(rows(ExifOrientation::Transpose), [[0, 3], [1, 4], [2, 5]]);
        assert_eq!(rows(ExifOrientation::Rotate90), [[3, 0], [4, 1], [5, 2]]);
        assert_eq!(rows(ExifOrientation::Transverse), [[5, 2], [4, 1], [3, 0]]);
        assert_eq!(rows(ExifOrientation::Rotate270), [[2, 5], [1, 4], [0, 3]]);
    }

    #[test]
    fn rejects_out_of_bounds_reads() {
        let image = image(ExifOrientation::Rotate90);
        let mut oriented = Oriented::new(&image);
        assert!(oriented.read_row(3, 0, &mut [0; 6]).is_err());
        assert!(oriented.read_row(0, 1, &mut [0; 6]).is_err());
    }
}
