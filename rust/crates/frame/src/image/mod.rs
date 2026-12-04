mod cube;
mod decode;
mod dither;
mod exif;
mod gamut;
#[cfg(feature = "heic")]
mod heic;
mod original;
mod resample;
mod source;
mod tone;

pub use decode::{DecodedImage, MAX_DECODED_PIXELS, decode_jpeg};
#[cfg(feature = "heic")]
pub use heic::{HeicImage, decode_heic};
pub use original::{
    Canvas, JpegError, MAX_ORIGINAL_DIMENSION, MAX_ORIGINAL_PIXELS, decode_original,
};
pub use source::{ExifOrientation, Generated, Oriented, RowSource};

use crate::panel::{Frame, Ink, PanelProfile};
use cube::ColourCube;
use dither::Ditherer;
use gamut::Gamut;
use resample::{Resampler, Span};
use tone::ToneMap;

const COLOUR_TABLE_SIZE: usize = 17;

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
    let (width, height) = (source.width(), source.height());
    if width == 0 || height == 0 || profile.width == 0 || profile.height == 0 {
        return Err(ImageError::Empty);
    }
    let crop = centre_crop(width, height, profile.width, profile.height);
    let mut resampler = Resampler::new(width, height, crop, (profile.width, profile.height));
    let colour = colour_table(profile);
    let mut ditherer = Ditherer::new(profile.adapted_palette(), profile.width);
    let mut pixels = vec![0.0; profile.width as usize * 3];
    let mut indices = vec![0; profile.width as usize];
    let mut frame = Frame::new(profile, profile.ink_code(Ink::White));
    for y in 0..profile.height {
        resampler.row(y, source, &mut pixels)?;
        for pixel in pixels.as_chunks_mut::<3>().0 {
            colour.apply(pixel);
        }
        ditherer.dither_row(&pixels, &mut indices);
        for (x, &index) in indices.iter().enumerate() {
            frame.set(x as u32, y, profile.code(usize::from(index)));
        }
    }
    Ok(frame)
}

fn colour_table(profile: &PanelProfile) -> ColourCube {
    let palette = profile.adapted_palette();
    let (tone, gamut) = (ToneMap::new(palette), Gamut::new(palette));
    ColourCube::new(COLOUR_TABLE_SIZE, |rgb| {
        let mut pixel = rgb;
        tone.apply(&mut pixel);
        gamut.map(&mut pixel);
        pixel
    })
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
    fn decoded_jpeg_renders_with_orientation_dimensions() {
        let bytes = decode::tests::jpeg(32, 16, |_, _| [200, 200, 200]);
        let rotated = decode::tests::with_orientation(&bytes, 8);
        let rendered = render_jpeg(&rotated, &Panel::Spectra6In7_3.profile()).unwrap();
        assert_eq!((rendered.source_width, rendered.source_height), (16, 32));
    }
}
