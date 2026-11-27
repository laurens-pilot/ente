use std::{error::Error, fs::File, io::BufWriter, path::Path};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use jpeg_encoder::{ColorType, Encoder};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

const LABEL_FONT: &[u8] =
    include_bytes!("../../../../../mobile/packages/ente_components/fonts/Inter-SemiBold.ttf");

pub type Outcome<T> = Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Picture {
    pub fn blank(width: usize, height: usize, shade: u8) -> Self {
        Self {
            width,
            height,
            rgb: vec![shade; width * height * 3],
        }
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let index = (y * self.width + x) * 3;
        [self.rgb[index], self.rgb[index + 1], self.rgb[index + 2]]
    }

    pub fn put(&mut self, x: usize, y: usize, rgb: [u8; 3]) {
        let index = (y * self.width + x) * 3;
        self.rgb[index..index + 3].copy_from_slice(&rgb);
    }

    pub fn load(path: &Path) -> Outcome<Self> {
        let bytes = std::fs::read(path)?;
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("png") => decode_png(&bytes),
            _ => decode_jpeg(&bytes),
        }
    }

    pub fn save(&self, path: &Path) -> Outcome<()> {
        let mut encoder = png::Encoder::new(
            BufWriter::new(File::create(path)?),
            self.width as u32,
            self.height as u32,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.rgb)?;
        writer.finish()?;
        Ok(())
    }

    pub fn thumbnail(&self, long_edge: usize, quality: u8) -> Outcome<Self> {
        let scale = long_edge as f32 / self.width.max(self.height) as f32;
        let width = (self.width as f32 * scale).round() as usize;
        let height = (self.height as f32 * scale).round() as usize;
        let small = self.area_resize_gamma(width, height);
        let mut bytes = Vec::new();
        Encoder::new(&mut bytes, quality).encode(
            &small.rgb,
            width as u16,
            height as u16,
            ColorType::Rgb,
        )?;
        decode_jpeg(&bytes)
    }

    fn area_resize_gamma(&self, width: usize, height: usize) -> Self {
        let mut out = Self::blank(width, height, 0);
        let (sx, sy) = (
            self.width as f32 / width as f32,
            self.height as f32 / height as f32,
        );
        for y in 0..height {
            let (top, bottom) = (y as f32 * sy, (y + 1) as f32 * sy);
            for x in 0..width {
                let (left, right) = (x as f32 * sx, (x + 1) as f32 * sx);
                let mut sum = [0.0f32; 3];
                let mut total = 0.0;
                for row in top.floor() as usize..(bottom.ceil() as usize).min(self.height) {
                    let cover_y = (bottom.min(row as f32 + 1.0) - top.max(row as f32)).max(0.0);
                    for column in left.floor() as usize..(right.ceil() as usize).min(self.width) {
                        let cover_x =
                            (right.min(column as f32 + 1.0) - left.max(column as f32)).max(0.0);
                        let weight = cover_x * cover_y;
                        for (channel, value) in sum.iter_mut().enumerate() {
                            *value += weight * f32::from(self.pixel(column, row)[channel]);
                        }
                        total += weight;
                    }
                }
                out.put(x, y, sum.map(|value| (value / total).round() as u8));
            }
        }
        out
    }

    pub fn crop(&self, x: usize, y: usize, width: usize, height: usize) -> Self {
        let mut out = Self::blank(width, height, 0);
        for row in 0..height {
            for column in 0..width {
                out.put(column, row, self.pixel(x + column, y + row));
            }
        }
        out
    }

    pub fn enlarged(&self, factor: usize) -> Self {
        let mut out = Self::blank(self.width * factor, self.height * factor, 0);
        for y in 0..out.height {
            for x in 0..out.width {
                out.put(x, y, self.pixel(x / factor, y / factor));
            }
        }
        out
    }
}

pub fn from_linear(linear: &[[f32; 3]], width: usize, height: usize) -> Picture {
    Picture {
        width,
        height,
        rgb: linear.iter().flat_map(|pixel| pixel.map(encode)).collect(),
    }
}

pub fn shrink_linear(linear: &[[f32; 3]], width: usize, height: usize, factor: usize) -> Picture {
    let (small_width, small_height) = (width / factor, height / factor);
    let mut out = Vec::with_capacity(small_width * small_height);
    for y in 0..small_height {
        for x in 0..small_width {
            let mut sum = [0.0f32; 3];
            for dy in 0..factor {
                for dx in 0..factor {
                    let pixel = linear[(y * factor + dy) * width + x * factor + dx];
                    for (total, value) in sum.iter_mut().zip(pixel) {
                        *total += value;
                    }
                }
            }
            out.push(sum.map(|value| value / (factor * factor) as f32));
        }
    }
    from_linear(&out, small_width, small_height)
}

pub fn decode(value: u8) -> f32 {
    let encoded = f32::from(value) / 255.0;
    if encoded <= 0.040_45 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

pub fn encode(value: f32) -> u8 {
    let value = value.clamp(0.0, 1.0);
    let encoded = if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

pub fn sheet(tiles: &[(String, Picture)], columns: usize) -> Picture {
    const GAP: usize = 8;
    const CAPTION: usize = 28;
    let tile_width = tiles.iter().map(|(_, tile)| tile.width).max().unwrap_or(1);
    let tile_height = tiles.iter().map(|(_, tile)| tile.height).max().unwrap_or(1);
    let rows = tiles.len().div_ceil(columns);
    let mut out = Picture::blank(
        columns * (tile_width + GAP) + GAP,
        rows * (tile_height + CAPTION + GAP) + GAP,
        40,
    );
    let font = FontRef::try_from_slice(LABEL_FONT).ok();
    for (index, (caption, tile)) in tiles.iter().enumerate() {
        let left = GAP + (index % columns) * (tile_width + GAP);
        let top = GAP + (index / columns) * (tile_height + CAPTION + GAP);
        if let Some(font) = &font {
            label(&mut out, font, caption, left, top + CAPTION - 8);
        }
        for y in 0..tile.height {
            for x in 0..tile.width {
                out.put(left + x, top + CAPTION + y, tile.pixel(x, y));
            }
        }
    }
    out
}

fn label(out: &mut Picture, font: &FontRef<'_>, text: &str, left: usize, baseline: usize) {
    let scaled = font.as_scaled(PxScale::from(18.0));
    let mut caret = left as f32;
    for character in text.chars() {
        let glyph = scaled
            .glyph_id(character)
            .with_scale_and_position(18.0, point(caret, baseline as f32));
        caret += scaled.h_advance(glyph.id);
        if let Some(outline) = font.outline_glyph(glyph) {
            let bounds = outline.px_bounds();
            outline.draw(|x, y, coverage| {
                let (px, py) = (
                    bounds.min.x as i64 + x as i64,
                    bounds.min.y as i64 + y as i64,
                );
                if px >= 0 && py >= 0 && (px as usize) < out.width && (py as usize) < out.height {
                    let shade = (40.0 + coverage * 215.0) as u8;
                    out.put(px as usize, py as usize, [shade; 3]);
                }
            });
        }
    }
}

fn decode_png(bytes: &[u8]) -> Outcome<Picture> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("png too large")?];
    let info = reader.next_frame(&mut buffer)?;
    let channels = info.color_type.samples();
    let pixels = &buffer[..info.buffer_size()];
    let rgb = pixels
        .chunks(channels)
        .flat_map(|pixel| match channels {
            1 | 2 => [pixel[0]; 3],
            _ => [pixel[0], pixel[1], pixel[2]],
        })
        .collect();
    Ok(Picture {
        width: info.width as usize,
        height: info.height as usize,
        rgb,
    })
}

fn decode_jpeg(bytes: &[u8]) -> Outcome<Picture> {
    let options = DecoderOptions::default()
        .set_strict_mode(false)
        .set_max_width(16384)
        .set_max_height(16384)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    let rgb = decoder.decode()?;
    let info = decoder.info().ok_or("missing JPEG info")?;
    Ok(Picture {
        width: usize::from(info.width),
        height: usize::from(info.height),
        rgb,
    })
}
