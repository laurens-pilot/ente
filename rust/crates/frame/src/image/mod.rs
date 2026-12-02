mod cube;
mod decode;
mod dither;
mod exif;
mod gamut;
#[cfg(feature = "heic")]
mod heic;
mod mixing;
mod options;
mod original;
mod resample;
mod source;
mod tone;

pub use decode::{DecodedImage, MAX_DECODED_PIXELS, decode_jpeg};
#[cfg(feature = "heic")]
pub use heic::{HeicImage, decode_heic};
pub use options::{Filter, GamutMapping, Halftone, InkChoice, Precision, RenderOptions};
pub use original::{
    Canvas, JpegError, MAX_ORIGINAL_DIMENSION, MAX_ORIGINAL_PIXELS, decode_original,
};
pub use source::{ExifOrientation, Generated, Oriented, RowSource};

use crate::panel::{Frame, PanelProfile};
use cube::ColourCube;
use dither::Ditherer;
use gamut::Gamut;
use resample::{Kernel, Resampler, Span};
use tone::ToneMap;

#[derive(Debug, thiserror::Error)]
pub enum ImageError {
    #[error("failed to decode the image: {0}")]
    Decode(String),
    #[error("a {width}x{height} image exceeds the decode limit")]
    TooLarge { width: u32, height: u32 },
    #[error("the source has no pixels")]
    Empty,
    #[error("a row outside the source was requested")]
    RowOutOfBounds,
    #[error(transparent)]
    Jpeg(#[from] JpegError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn full(profile: &PanelProfile) -> Self {
        Self {
            x: 0,
            y: 0,
            width: profile.width,
            height: profile.height,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rendered {
    pub frame: Frame,
    pub source_width: u32,
    pub source_height: u32,
}

pub fn render_jpeg(bytes: &[u8], profile: &PanelProfile) -> Result<Rendered, ImageError> {
    let image = decode_jpeg(bytes)?;
    let mut source = Oriented::new(&image);
    let (source_width, source_height) = (source.width(), source.height());
    let frame = render(&mut source, profile)?;
    Ok(Rendered {
        frame,
        source_width,
        source_height,
    })
}

pub fn render(source: &mut dyn RowSource, profile: &PanelProfile) -> Result<Frame, ImageError> {
    render_with(source, profile, &RenderOptions::for_profile(profile))
}

pub fn render_with(
    source: &mut dyn RowSource,
    profile: &PanelProfile,
    options: &RenderOptions,
) -> Result<Frame, ImageError> {
    let mut frame = blank_frame(profile);
    render_into_with(source, profile, &mut frame, Rect::full(profile), options)?;
    Ok(frame)
}

pub fn render_into(
    source: &mut dyn RowSource,
    profile: &PanelProfile,
    frame: &mut Frame,
    region: Rect,
) -> Result<(), ImageError> {
    render_into_with(
        source,
        profile,
        frame,
        region,
        &RenderOptions::for_profile(profile),
    )
}

pub fn render_into_with(
    source: &mut dyn RowSource,
    profile: &PanelProfile,
    frame: &mut Frame,
    region: Rect,
    options: &RenderOptions,
) -> Result<(), ImageError> {
    let mut pipeline = Pipeline::new(source, profile, region, options)?;
    pipeline.run(source, profile, frame, region, &mut |_, _| {})
}

pub fn render_with_target(
    source: &mut dyn RowSource,
    profile: &PanelProfile,
    options: &RenderOptions,
) -> Result<(Frame, Vec<f32>), ImageError> {
    let mut frame = blank_frame(profile);
    let region = Rect::full(profile);
    let mut target = vec![0.0; region.width as usize * region.height as usize * 3];
    let row_floats = region.width as usize * 3;
    let mut pipeline = Pipeline::new(source, profile, region, options)?;
    pipeline.run(source, profile, &mut frame, region, &mut |y, row| {
        target[y as usize * row_floats..(y as usize + 1) * row_floats].copy_from_slice(row);
    })?;
    Ok((frame, target))
}

fn blank_frame(profile: &PanelProfile) -> Frame {
    let white = profile
        .index_of(crate::panel::Ink::White)
        .map_or(0, |index| profile.code(index));
    Frame::new(profile, white)
}

pub(crate) fn centre_crop(
    source_width: u32,
    source_height: u32,
    width: u32,
    height: u32,
) -> (Span, Span) {
    let (sw, sh) = (f64::from(source_width), f64::from(source_height));
    let target = f64::from(width) / f64::from(height);
    if sw / sh > target {
        let length = sh * target;
        (
            Span {
                start: (sw - length) / 2.0,
                length,
            },
            Span {
                start: 0.0,
                length: sh,
            },
        )
    } else {
        let length = sw / target;
        (
            Span {
                start: 0.0,
                length: sw,
            },
            Span {
                start: (sh - length) / 2.0,
                length,
            },
        )
    }
}

enum Colour {
    Exact(ToneMap, Gamut),
    Table(ColourCube),
}

impl Colour {
    fn new(profile: &PanelProfile, options: &RenderOptions) -> Self {
        let palette = profile.adapted_palette();
        let (tone, gamut) = (ToneMap::new(palette), Gamut::new(palette, options.gamut));
        match options.precision {
            Precision::Exact => Self::Exact(tone, gamut),
            Precision::Table(size) => Self::Table(ColourCube::new(size, |rgb| {
                let mut pixel = rgb;
                tone.apply(&mut pixel);
                gamut.map(&mut pixel);
                pixel
            })),
        }
    }

    fn apply(&self, pixel: &mut [f32]) {
        match self {
            Self::Exact(tone, gamut) => {
                tone.apply(pixel);
                gamut.map(pixel);
            }
            Self::Table(cube) => cube.apply(pixel),
        }
    }
}

pub(crate) struct Pipeline {
    resampler: Resampler,
    colour: Colour,
    ditherer: Ditherer,
    pixels: Vec<f32>,
    indices: Vec<u8>,
}

impl Pipeline {
    pub(crate) fn new(
        source: &dyn RowSource,
        profile: &PanelProfile,
        region: Rect,
        options: &RenderOptions,
    ) -> Result<Self, ImageError> {
        let (width, height) = (source.width(), source.height());
        if width == 0 || height == 0 || region.width == 0 || region.height == 0 {
            return Err(ImageError::Empty);
        }
        let crop = centre_crop(width, height, region.width, region.height);
        let kernel = Kernel {
            filter: options.filter,
            sharpen: f64::from(options.sharpen),
        };
        Ok(Self {
            resampler: Resampler::new(width, height, crop, (region.width, region.height), kernel),
            colour: Colour::new(profile, options),
            ditherer: Ditherer::new(profile.adapted_palette(), region.width, *options),
            pixels: vec![0.0; region.width as usize * 3],
            indices: vec![0; region.width as usize],
        })
    }

    fn run(
        &mut self,
        source: &mut dyn RowSource,
        profile: &PanelProfile,
        frame: &mut Frame,
        region: Rect,
        inspect: &mut dyn FnMut(u32, &[f32]),
    ) -> Result<(), ImageError> {
        for y in 0..region.height {
            self.resampler.row(y, source, &mut self.pixels)?;
            for pixel in self.pixels.as_chunks_mut::<3>().0 {
                self.colour.apply(pixel);
            }
            inspect(y, &self.pixels);
            self.ditherer.dither_row(&self.pixels, &mut self.indices);
            for (x, &index) in self.indices.iter().enumerate() {
                frame.set(
                    region.x + x as u32,
                    region.y + y,
                    profile.code(index as usize),
                );
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{Ink, Panel};

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn centre_crop_keeps_the_middle() {
        let (x, y) = centre_crop(4000, 3000, 1200, 1600);
        assert!(close(x.length, 2250.0) && close(x.start, 875.0));
        assert!(close(y.length, 3000.0) && close(y.start, 0.0));
        let (x, y) = centre_crop(600, 1600, 800, 480);
        assert!(close(x.length, 600.0) && close(y.length, 360.0) && close(y.start, 620.0));
    }

    #[test]
    fn renders_flat_colours_to_matching_inks() {
        for panel in Panel::ALL {
            let profile = panel.profile();
            let white = profile.code(profile.index_of(Ink::White).unwrap());
            let black = profile.code(profile.index_of(Ink::Black).unwrap());
            let frame = render(&mut Generated::new(40, 30, |_, _| [255; 3]), &profile).unwrap();
            assert_eq!((frame.width, frame.height), (profile.width, profile.height));
            assert!((0..profile.width).all(|x| frame.code(x, profile.height / 2) == white));
            let frame = render(&mut Generated::new(40, 30, |_, _| [0; 3]), &profile).unwrap();
            assert!((0..profile.width).all(|x| frame.code(x, 3) == black));
        }
    }

    #[test]
    fn ink_colours_keep_their_hue() {
        let profile = Panel::Spectra6In7_3.profile();
        for ink in [Ink::Red, Ink::Yellow, Ink::Blue, Ink::Green] {
            let rgb = profile.preview_rgb(profile.code(profile.index_of(ink).unwrap()));
            let frame = render(&mut Generated::new(16, 16, move |_, _| rgb), &profile).unwrap();
            let mut usage = [0usize; 16];
            for y in 0..profile.height {
                for x in 0..profile.width {
                    usage[frame.code(x, y) as usize] += 1;
                }
            }
            let neutral =
                [Ink::Black, Ink::White].map(|ink| profile.code(profile.index_of(ink).unwrap()));
            let dominant = (0..16u8)
                .filter(|code| !neutral.contains(code))
                .max_by_key(|&code| usage[code as usize])
                .unwrap();
            assert_eq!(
                dominant,
                profile.code(profile.index_of(ink).unwrap()),
                "{ink:?}"
            );
            assert!(
                usage[dominant as usize] * 4 > usage.iter().sum::<usize>(),
                "{ink:?}"
            );
        }
    }

    #[test]
    fn renders_into_a_region_only() {
        let profile = Panel::Bwry2In9.profile();
        let mut frame = Frame::new(&profile, 0b01);
        let region = Rect {
            x: 8,
            y: 10,
            width: 16,
            height: 20,
        };
        render_into(
            &mut Generated::new(4, 4, |_, _| [0; 3]),
            &profile,
            &mut frame,
            region,
        )
        .unwrap();
        assert_eq!(frame.code(8, 10), 0b00);
        assert_eq!(frame.code(23, 29), 0b00);
        assert_eq!(frame.code(7, 10), 0b01);
        assert_eq!(frame.code(24, 29), 0b01);
        assert_eq!(frame.code(8, 30), 0b01);
    }

    #[test]
    fn decoded_jpeg_renders_with_orientation_dimensions() {
        let bytes = decode::tests::jpeg(32, 16, |_, _| [200, 200, 200]);
        let rotated = decode::tests::with_orientation(&bytes, 8);
        let rendered = render_jpeg(&rotated, &Panel::Spectra6In7_3.profile()).unwrap();
        assert_eq!((rendered.source_width, rendered.source_height), (16, 32));
    }
}
