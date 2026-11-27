use super::{Filter, ImageError, RowSource};
use crate::color::srgb_to_linear_table;

const SHARPEN_SPACING: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    pub(crate) start: f64,
    pub(crate) length: f64,
}

struct Axis {
    taps: usize,
    indices: Vec<u32>,
    weights: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Kernel {
    pub(crate) filter: Filter,
    pub(crate) sharpen: f64,
}

impl Kernel {
    fn support(self) -> f64 {
        let base = match self.filter {
            Filter::Mitchell | Filter::CatmullRom => 2.0,
            Filter::Lanczos3 => 3.0,
        };
        if self.sharpen > 0.0 {
            base + SHARPEN_SPACING
        } else {
            base
        }
    }

    fn weight(self, x: f64) -> f64 {
        let base = self.base(x);
        if self.sharpen <= 0.0 {
            return base;
        }
        let blurred = 0.25 * self.base(x - SHARPEN_SPACING)
            + 0.5 * base
            + 0.25 * self.base(x + SHARPEN_SPACING);
        base + self.sharpen * (base - blurred)
    }

    fn base(self, x: f64) -> f64 {
        match self.filter {
            Filter::Mitchell => cubic(x, 1.0 / 3.0, 1.0 / 3.0),
            Filter::CatmullRom => cubic(x, 0.0, 0.5),
            Filter::Lanczos3 => lanczos(x, 3.0),
        }
    }
}

impl Axis {
    fn new(span: Span, source_length: u32, target_length: u32, kernel: Kernel) -> Self {
        let scale = span.length / f64::from(target_length);
        let filter_scale = scale.max(1.0);
        let radius = kernel.support() * filter_scale;
        let taps = (2.0 * radius).ceil() as usize + 1;
        let last = i64::from(source_length) - 1;
        let mut indices = Vec::with_capacity(taps * target_length as usize);
        let mut weights = Vec::with_capacity(taps * target_length as usize);
        let mut row = Vec::with_capacity(taps);
        for target in 0..target_length {
            let center = span.start + (f64::from(target) + 0.5) * scale;
            let first = (center - radius - 0.5).ceil() as i64;
            row.clear();
            for tap in 0..taps as i64 {
                let index = first + tap;
                let distance = (index as f64 + 0.5 - center) / filter_scale;
                row.push((index.clamp(0, last) as u32, kernel.weight(distance)));
            }
            let total: f64 = row.iter().map(|(_, weight)| weight).sum();
            for &(index, weight) in &row {
                indices.push(index);
                weights.push((weight / total) as f32);
            }
        }
        Self {
            taps,
            indices,
            weights,
        }
    }

    fn taps(&self, target: usize) -> impl Iterator<Item = (u32, f32)> + '_ {
        let range = target * self.taps..(target + 1) * self.taps;
        self.indices[range.clone()]
            .iter()
            .copied()
            .zip(self.weights[range].iter().copied())
    }

    fn bounds(&self, target: usize) -> (u32, u32) {
        let range = target * self.taps..(target + 1) * self.taps;
        let indices = &self.indices[range];
        let low = indices.iter().copied().min().unwrap_or(0);
        let high = indices.iter().copied().max().unwrap_or(0);
        (low, high)
    }
}

fn cubic(x: f64, b: f64, c: f64) -> f64 {
    let x = x.abs();
    let value = if x < 1.0 {
        (12.0 - 9.0 * b - 6.0 * c) * x * x * x
            + (-18.0 + 12.0 * b + 6.0 * c) * x * x
            + (6.0 - 2.0 * b)
    } else if x < 2.0 {
        (-b - 6.0 * c) * x * x * x
            + (6.0 * b + 30.0 * c) * x * x
            + (-12.0 * b - 48.0 * c) * x
            + (8.0 * b + 24.0 * c)
    } else {
        0.0
    };
    value / 6.0
}

fn lanczos(x: f64, lobes: f64) -> f64 {
    if x.abs() >= lobes {
        0.0
    } else {
        sinc(x) * sinc(x / lobes)
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let angle = std::f64::consts::PI * x;
        angle.sin() / angle
    }
}

pub(crate) struct Resampler {
    target_width: usize,
    horizontal: Axis,
    vertical: Axis,
    columns: (u32, u32),
    lut: [f32; 256],
    source_row: Vec<u8>,
    ring: Vec<f32>,
    ring_rows: usize,
    next_row: u32,
}

impl Resampler {
    pub(crate) fn new(
        source_width: u32,
        source_height: u32,
        crop: (Span, Span),
        target: (u32, u32),
        kernel: Kernel,
    ) -> Self {
        let (target_width, target_height) = target;
        let horizontal = Axis::new(crop.0, source_width, target_width, kernel);
        let vertical = Axis::new(crop.1, source_height, target_height, kernel);
        let low = horizontal.indices.iter().copied().min().unwrap_or(0);
        let high = horizontal.indices.iter().copied().max().unwrap_or(0);
        let ring_rows = vertical.taps;
        let row_floats = target_width as usize * 3;
        Self {
            target_width: target_width as usize,
            columns: (low, high),
            source_row: vec![0; (high - low + 1) as usize * 3],
            ring: vec![0.0; ring_rows * row_floats],
            ring_rows,
            lut: srgb_to_linear_table(),
            horizontal,
            vertical,
            next_row: 0,
        }
    }

    pub(crate) fn row(
        &mut self,
        target: u32,
        source: &mut dyn RowSource,
        out: &mut [f32],
    ) -> Result<(), ImageError> {
        let (low, high) = self.vertical.bounds(target as usize);
        let mut row = self.next_row.max(low);
        while row <= high {
            self.load(row, source)?;
            row += 1;
        }
        self.next_row = self.next_row.max(high + 1);
        out.fill(0.0);
        let row_floats = self.target_width * 3;
        for (index, weight) in self.vertical.taps(target as usize) {
            let slot = index as usize % self.ring_rows;
            let stored = &self.ring[slot * row_floats..(slot + 1) * row_floats];
            for (value, sample) in out.iter_mut().zip(stored) {
                *value += weight * sample;
            }
        }
        for value in out.iter_mut() {
            *value = value.clamp(0.0, 1.0);
        }
        Ok(())
    }

    fn load(&mut self, row: u32, source: &mut dyn RowSource) -> Result<(), ImageError> {
        source.read_row(row, self.columns.0, &mut self.source_row)?;
        let row_floats = self.target_width * 3;
        let slot = row as usize % self.ring_rows;
        let stored = &mut self.ring[slot * row_floats..(slot + 1) * row_floats];
        for (target, pixel) in stored.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let mut sum = [0.0f32; 3];
            for (index, weight) in self.horizontal.taps(target) {
                let offset = (index - self.columns.0) as usize * 3;
                for (channel, value) in sum.iter_mut().enumerate() {
                    *value += weight * self.lut[self.source_row[offset + channel] as usize];
                }
            }
            *pixel = sum;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::source::Generated;

    const MITCHELL: Kernel = Kernel {
        filter: Filter::Mitchell,
        sharpen: 0.0,
    };

    fn full(length: u32) -> Span {
        Span {
            start: 0.0,
            length: f64::from(length),
        }
    }

    fn resample(
        source: &mut dyn RowSource,
        crop: (Span, Span),
        width: u32,
        height: u32,
    ) -> Vec<Vec<f32>> {
        let mut resampler = Resampler::new(
            source.width(),
            source.height(),
            crop,
            (width, height),
            MITCHELL,
        );
        (0..height)
            .map(|y| {
                let mut row = vec![0.0; width as usize * 3];
                resampler.row(y, source, &mut row).unwrap();
                row
            })
            .collect()
    }

    #[test]
    fn weights_are_normalised() {
        for filter in [Filter::Mitchell, Filter::CatmullRom, Filter::Lanczos3] {
            for sharpen in [0.0, 0.8] {
                let kernel = Kernel { filter, sharpen };
                for (source, target) in [(10, 31), (31, 10), (720, 1200), (4000, 1200)] {
                    let axis = Axis::new(full(source), source, target, kernel);
                    for index in 0..target as usize {
                        let total: f32 = axis.taps(index).map(|(_, weight)| weight).sum();
                        assert!((total - 1.0).abs() < 1e-5);
                    }
                }
            }
        }
    }

    #[test]
    fn flat_colour_stays_flat_in_linear_light() {
        let mut source = Generated::new(7, 5, |_, _| [128, 64, 255]);
        let expected = [128u8, 64, 255].map(crate::color::srgb8_to_linear);
        for row in resample(&mut source, (full(7), full(5)), 23, 11) {
            for pixel in row.chunks(3) {
                for (value, expected) in pixel.iter().zip(expected) {
                    assert!((value - expected).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn averages_light_not_gamma_encoded_values() {
        let mut source = Generated::new(
            64,
            64,
            |x, y| if (x + y) % 2 == 0 { [255; 3] } else { [0; 3] },
        );
        let rows = resample(&mut source, (full(64), full(64)), 4, 4);
        for value in rows.iter().flatten() {
            assert!((value - 0.5).abs() < 0.02, "{value}");
        }
    }

    #[test]
    fn crop_selects_the_requested_region() {
        let mut source = Generated::new(30, 10, |x, _| {
            if (10..20).contains(&x) {
                [255; 3]
            } else {
                [0; 3]
            }
        });
        let crop = (
            Span {
                start: 10.0,
                length: 10.0,
            },
            full(10),
        );
        let rows = resample(&mut source, crop, 20, 20);
        let centre = rows[10][10 * 3];
        assert!(centre > 0.99);
        assert!(rows[10][0] > 0.6);
    }

    #[test]
    fn reads_source_rows_in_order_and_at_most_once() {
        struct Recording {
            rows: Vec<u32>,
        }
        impl RowSource for Recording {
            fn width(&self) -> u32 {
                50
            }
            fn height(&self) -> u32 {
                40
            }
            fn read_row(&mut self, y: u32, _: u32, rgb: &mut [u8]) -> Result<(), ImageError> {
                self.rows.push(y);
                rgb.fill(100);
                Ok(())
            }
        }
        for (height, target) in [(40, 100), (40, 7)] {
            let mut source = Recording { rows: Vec::new() };
            resample(&mut source, (full(50), full(height)), 9, target);
            assert!(source.rows.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}
