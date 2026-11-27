use crate::image::{ExifOrientation, ImageError, RowSource, resample::Span};

const WEIGHT_BITS: u32 = 12;
const WEIGHT_ONE: u32 = 1 << WEIGHT_BITS;
const ROUNDING: u32 = 1 << (2 * WEIGHT_BITS - 1);
const COLOUR_BITS: u32 = 16;
const KR: f64 = 0.299;
const KB: f64 = 0.114;
const KG: f64 = 1.0 - KR - KB;
const RED_FROM_CR: i32 = fixed(2.0 * (1.0 - KR));
const BLUE_FROM_CB: i32 = fixed(2.0 * (1.0 - KB));
const GREEN_FROM_CB: i32 = fixed(2.0 * KB * (1.0 - KB) / KG);
const GREEN_FROM_CR: i32 = fixed(2.0 * KR * (1.0 - KR) / KG);

const fn fixed(value: f64) -> i32 {
    (value * (1 << COLOUR_BITS) as f64 + 0.5) as i32
}

pub struct Canvas {
    width: u32,
    height: u32,
    source_width: u32,
    source_height: u32,
    luma: Vec<u8>,
    chroma: Option<Chroma>,
}

struct Chroma {
    width: usize,
    height: usize,
    blue: Vec<u8>,
    red: Vec<u8>,
}

impl Canvas {
    pub fn source_size(&self) -> (u32, u32) {
        (self.source_width, self.source_height)
    }
}

impl RowSource for Canvas {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn read_row(&mut self, y: u32, x_start: u32, rgb: &mut [u8]) -> Result<(), ImageError> {
        let count = rgb.len() / 3;
        if y >= self.height || x_start as usize + count > self.width as usize {
            return Err(ImageError::RowOutOfBounds);
        }
        let start = y as usize * self.width as usize + x_start as usize;
        let luma = &self.luma[start..start + count];
        let pixels = rgb.as_chunks_mut::<3>().0.iter_mut().zip(luma);
        match &self.chroma {
            None => pixels.for_each(|(pixel, &value)| *pixel = [value; 3]),
            Some(chroma) => {
                let rows = chroma.neighbours(y as usize, chroma.height);
                for (offset, (pixel, &value)) in pixels.enumerate() {
                    let columns = chroma.neighbours(x_start as usize + offset, chroma.width);
                    *pixel = to_rgb(
                        value,
                        chroma.sample(&chroma.blue, rows, columns),
                        chroma.sample(&chroma.red, rows, columns),
                    );
                }
            }
        }
        Ok(())
    }
}

impl Chroma {
    fn neighbours(&self, position: usize, length: usize) -> (usize, usize) {
        let near = (position / 2).min(length - 1);
        let far = if position.is_multiple_of(2) {
            near.saturating_sub(1)
        } else {
            (near + 1).min(length - 1)
        };
        (near, far)
    }

    fn sample(&self, plane: &[u8], rows: (usize, usize), columns: (usize, usize)) -> u8 {
        let at = |row: usize, column: usize| u32::from(plane[row * self.width + column]);
        let sum = 9 * at(rows.0, columns.0)
            + 3 * at(rows.0, columns.1)
            + 3 * at(rows.1, columns.0)
            + at(rows.1, columns.1);
        ((sum + 8) / 16) as u8
    }
}

fn to_rgb(luma: u8, blue: u8, red: u8) -> [u8; 3] {
    let luma = (i32::from(luma) << COLOUR_BITS) + (1 << (COLOUR_BITS - 1));
    let (blue, red) = (i32::from(blue) - 128, i32::from(red) - 128);
    [
        luma + RED_FROM_CR * red,
        luma - GREEN_FROM_CB * blue - GREEN_FROM_CR * red,
        luma + BLUE_FROM_CB * blue,
    ]
    .map(|value| (value >> COLOUR_BITS).clamp(0, 255) as u8)
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub(super) source_width: u32,
    pub(super) source_height: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) orientation: ExifOrientation,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PlaneGeometry {
    pub(super) scaled_width: u32,
    pub(super) scaled_height: u32,
    pub(super) crop: (Span, Span),
    pub(super) plane_width: u32,
    pub(super) plane_height: u32,
}

pub(super) struct CanvasBuilder {
    layout: Layout,
    planes: Vec<PlaneResampler>,
}

impl CanvasBuilder {
    pub(super) fn new(layout: Layout, planes: &[PlaneGeometry]) -> Self {
        Self {
            layout,
            planes: planes
                .iter()
                .map(|geometry| PlaneResampler::new(geometry, layout.orientation))
                .collect(),
        }
    }

    pub(super) fn push(&mut self, plane: usize, row: usize, samples: &[u8]) {
        self.planes[plane].push(row, samples);
    }

    pub(super) fn finish(self) -> Canvas {
        let mut planes = self.planes.into_iter().map(|plane| plane.plane);
        let luma = planes.next().unwrap_or_default();
        let chroma = match (planes.next(), planes.next()) {
            (Some(blue), Some(red)) => Some(Chroma {
                width: self.layout.width.div_ceil(2) as usize,
                height: self.layout.height.div_ceil(2) as usize,
                blue,
                red,
            }),
            _ => None,
        };
        Canvas {
            width: self.layout.width,
            height: self.layout.height,
            source_width: self.layout.source_width,
            source_height: self.layout.source_height,
            luma,
            chroma,
        }
    }
}

struct Taps {
    first: u32,
    offset: u32,
    count: u32,
}

struct Axis {
    taps: Vec<Taps>,
    weights: Vec<u16>,
}

impl Axis {
    fn new(span: Span, source_length: u32, target_length: u32) -> Self {
        let source = f64::from(source_length.max(1));
        let step = span.length / f64::from(target_length);
        let mut taps = Vec::with_capacity(target_length as usize);
        let mut weights = Vec::new();
        for target in 0..target_length {
            let mut low = (span.start + f64::from(target) * step).clamp(0.0, source - 1.0);
            let mut high = (span.start + f64::from(target + 1) * step).clamp(0.0, source);
            if high <= low {
                low = low.floor();
                high = low + 1.0;
            }
            let first = low.floor() as usize;
            let last = (high.ceil() as usize).clamp(first + 1, source as usize);
            let offset = weights.len();
            let mut covered = 0.0;
            let mut assigned = 0u32;
            for index in first..last {
                covered += high.min(index as f64 + 1.0) - low.max(index as f64);
                let cumulative = if index + 1 == last {
                    WEIGHT_ONE
                } else {
                    ((covered / (high - low)) * f64::from(WEIGHT_ONE)).round() as u32
                };
                let cumulative = cumulative.clamp(assigned, WEIGHT_ONE);
                weights.push((cumulative - assigned) as u16);
                assigned = cumulative;
            }
            taps.push(Taps {
                first: first as u32,
                offset: offset as u32,
                count: (last - first) as u32,
            });
        }
        Self { taps, weights }
    }

    fn weights(&self, target: usize) -> (usize, &[u16]) {
        let taps = &self.taps[target];
        let offset = taps.offset as usize;
        (
            taps.first as usize,
            &self.weights[offset..offset + taps.count as usize],
        )
    }

    fn first(&self) -> usize {
        self.taps.first().map_or(0, |taps| taps.first as usize)
    }

    fn last(&self, target: usize) -> usize {
        let taps = &self.taps[target];
        (taps.first + taps.count - 1) as usize
    }

    fn widest(&self) -> usize {
        self.taps
            .iter()
            .map(|taps| taps.count as usize)
            .max()
            .unwrap_or(1)
    }
}

struct Placement {
    orientation: ExifOrientation,
    width: usize,
    height: usize,
    plane_width: usize,
}

impl Placement {
    fn index(&self, x: usize, y: usize) -> usize {
        let (w, h) = (self.width, self.height);
        let (column, row) = match self.orientation {
            ExifOrientation::Normal => (x, y),
            ExifOrientation::FlipHorizontal => (w - 1 - x, y),
            ExifOrientation::Rotate180 => (w - 1 - x, h - 1 - y),
            ExifOrientation::FlipVertical => (x, h - 1 - y),
            ExifOrientation::Transpose => (y, x),
            ExifOrientation::Rotate90 => (h - 1 - y, x),
            ExifOrientation::Transverse => (h - 1 - y, w - 1 - x),
            ExifOrientation::Rotate270 => (y, w - 1 - x),
        };
        row * self.plane_width + column
    }
}

struct PlaneResampler {
    columns: Axis,
    rows: Axis,
    ring: Vec<u32>,
    ring_rows: usize,
    sums: Vec<u32>,
    next_output: usize,
    placement: Placement,
    plane: Vec<u8>,
}

impl PlaneResampler {
    fn new(geometry: &PlaneGeometry, orientation: ExifOrientation) -> Self {
        let swaps = orientation.swaps_axes();
        let (width, height) = if swaps {
            (geometry.plane_height, geometry.plane_width)
        } else {
            (geometry.plane_width, geometry.plane_height)
        };
        let columns = Axis::new(geometry.crop.0, geometry.scaled_width, width);
        let rows = Axis::new(geometry.crop.1, geometry.scaled_height, height);
        let ring_rows = rows.widest();
        Self {
            ring: vec![0; ring_rows * width as usize],
            sums: vec![0; width as usize],
            ring_rows,
            columns,
            rows,
            next_output: 0,
            placement: Placement {
                orientation,
                width: width as usize,
                height: height as usize,
                plane_width: geometry.plane_width as usize,
            },
            plane: vec![0; geometry.plane_width as usize * geometry.plane_height as usize],
        }
    }

    fn push(&mut self, row: usize, samples: &[u8]) {
        let width = self.placement.width;
        if self.next_output >= self.placement.height || row < self.rows.first() {
            return;
        }
        let slot = row % self.ring_rows;
        let reduced = &mut self.ring[slot * width..(slot + 1) * width];
        for (target, value) in reduced.iter_mut().enumerate() {
            let (first, weights) = self.columns.weights(target);
            *value = weights
                .iter()
                .zip(&samples[first.min(samples.len())..])
                .map(|(&weight, &sample)| u32::from(weight) * u32::from(sample))
                .sum();
        }
        while self.next_output < self.placement.height && self.rows.last(self.next_output) <= row {
            self.emit(self.next_output);
            self.next_output += 1;
        }
    }

    fn emit(&mut self, output: usize) {
        let width = self.placement.width;
        let (first, weights) = self.rows.weights(output);
        self.sums.fill(ROUNDING);
        for (offset, &weight) in weights.iter().enumerate() {
            let slot = (first + offset) % self.ring_rows;
            let reduced = &self.ring[slot * width..(slot + 1) * width];
            for (sum, &value) in self.sums.iter_mut().zip(reduced) {
                *sum += u32::from(weight) * value;
            }
        }
        for (x, &sum) in self.sums.iter().enumerate() {
            let index = self.placement.index(x, output);
            self.plane[index] = (sum >> (2 * WEIGHT_BITS)) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: f64, length: f64) -> Span {
        Span { start, length }
    }

    #[test]
    fn axis_weights_sum_to_one_and_stay_inside_the_source() {
        for (crop, source, target) in [
            (span(0.0, 1512.0), 1512, 1200),
            (span(137.5, 1134.0), 1512, 900),
            (span(0.0, 10.0), 10, 31),
            (span(0.3, 7.4), 8, 3),
        ] {
            let axis = Axis::new(crop, source, target);
            for target in 0..target as usize {
                let (first, weights) = axis.weights(target);
                assert_eq!(
                    weights.iter().map(|&w| u32::from(w)).sum::<u32>(),
                    WEIGHT_ONE
                );
                assert!(first + weights.len() <= source as usize);
            }
        }
    }

    #[test]
    fn converts_neutral_and_saturated_colours() {
        assert_eq!(to_rgb(128, 128, 128), [128, 128, 128]);
        assert_eq!(to_rgb(0, 128, 128), [0, 0, 0]);
        assert_eq!(to_rgb(255, 128, 128), [255, 255, 255]);
        let red = to_rgb(76, 85, 255);
        assert!(red[0] > 250 && red[1] < 5 && red[2] < 5, "{red:?}");
    }
}
