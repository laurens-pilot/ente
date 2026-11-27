use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use super::{ImageError, exif, source::ExifOrientation};

pub const MAX_DECODED_PIXELS: u64 = 1 << 20;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub orientation: ExifOrientation,
}

pub fn decode_jpeg(bytes: &[u8]) -> Result<DecodedImage, ImageError> {
    let mut decoder = JpegDecoder::new_with_options(
        ZCursor::new(bytes),
        DecoderOptions::default().set_strict_mode(false),
    );
    decoder.decode_headers().map_err(decode_error)?;
    let info = decoder
        .info()
        .ok_or(ImageError::Decode("missing JPEG headers".into()))?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    if width == 0 || height == 0 {
        return Err(ImageError::Decode("empty JPEG".into()));
    }
    if u64::from(width) * u64::from(height) > MAX_DECODED_PIXELS {
        return Err(ImageError::TooLarge { width, height });
    }
    let orientation = decoder
        .exif()
        .and_then(|data| exif::orientation(data))
        .unwrap_or_default();
    let grey = matches!(
        decoder.input_colorspace(),
        Some(ColorSpace::Luma | ColorSpace::LumaA)
    );
    let output = if grey {
        ColorSpace::Luma
    } else {
        ColorSpace::RGB
    };
    decoder.set_options(decoder.options().jpeg_set_out_colorspace(output));
    let size = decoder
        .output_buffer_size()
        .ok_or(ImageError::Decode("missing JPEG output size".into()))?;
    let mut decoded = vec![0; size];
    decoder.decode_into(&mut decoded).map_err(decode_error)?;
    let pixels = if grey {
        decoded.iter().flat_map(|&value| [value; 3]).collect()
    } else {
        decoded
    };
    if pixels.len() != width as usize * height as usize * 3 {
        return Err(ImageError::Decode("unexpected JPEG output size".into()));
    }
    Ok(DecodedImage {
        width,
        height,
        pixels,
        orientation,
    })
}

fn decode_error(error: zune_jpeg::errors::DecodeErrors) -> ImageError {
    ImageError::Decode(error.to_string())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use jpeg_encoder::{ColorType, Encoder};

    pub(crate) fn jpeg(width: u16, height: u16, pixel: impl Fn(u16, u16) -> [u8; 3]) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(usize::from(width) * usize::from(height) * 3);
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&pixel(x, y));
            }
        }
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes, 95)
            .encode(&rgb, width, height, ColorType::Rgb)
            .unwrap();
        bytes
    }

    pub(crate) fn with_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
        let mut tiff = b"MM\0\x2a\0\0\0\x08\0\x01".to_vec();
        tiff.extend_from_slice(&0x0112u16.to_be_bytes());
        tiff.extend_from_slice(&3u16.to_be_bytes());
        tiff.extend_from_slice(&1u32.to_be_bytes());
        tiff.extend_from_slice(&orientation.to_be_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let mut segment = b"Exif\0\0".to_vec();
        segment.extend_from_slice(&tiff);
        let mut out = jpeg[..2].to_vec();
        out.extend_from_slice(&[0xff, 0xe1]);
        out.extend_from_slice(&((segment.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&segment);
        out.extend_from_slice(&jpeg[2..]);
        out
    }

    #[test]
    fn decodes_rgb_and_reads_orientation() {
        let bytes = jpeg(16, 8, |x, _| if x < 8 { [255, 0, 0] } else { [0, 0, 255] });
        let image = decode_jpeg(&with_orientation(&bytes, 6)).unwrap();
        assert_eq!((image.width, image.height), (16, 8));
        assert_eq!(image.orientation, ExifOrientation::Rotate90);
        let left = &image.pixels[..3];
        assert!(left[0] > 200 && left[2] < 60, "{left:?}");
        assert_eq!(
            decode_jpeg(&bytes).unwrap().orientation,
            ExifOrientation::Normal
        );
    }

    #[test]
    fn expands_greyscale() {
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes, 90)
            .encode(&[128; 64], 8, 8, ColorType::Luma)
            .unwrap();
        let image = decode_jpeg(&bytes).unwrap();
        assert_eq!(image.pixels.len(), 8 * 8 * 3);
        assert!(image.pixels.iter().all(|&v| (120..=136).contains(&v)));
    }

    #[test]
    fn rejects_garbage_and_oversized_images() {
        assert!(decode_jpeg(b"not a jpeg").is_err());
        let wide = jpeg(2048, 600, |_, _| [0, 0, 0]);
        assert!(matches!(
            decode_jpeg(&wide),
            Err(ImageError::TooLarge { .. })
        ));
    }
}
