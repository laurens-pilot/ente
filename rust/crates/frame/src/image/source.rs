use super::ImageError;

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
