use crate::display::color::{CubeRoot, LinearRgb, Oklab};

const PAD: usize = 2;
const ERROR_LIMIT: f32 = 0.05;
const STUCKI_DIVISOR: f32 = 42.0;
const STUCKI: [(isize, usize, u8); 12] = [
    (1, 0, 8),
    (2, 0, 4),
    (-2, 1, 2),
    (-1, 1, 4),
    (0, 1, 8),
    (1, 1, 4),
    (2, 1, 2),
    (-2, 2, 1),
    (-1, 2, 2),
    (0, 2, 4),
    (1, 2, 2),
    (2, 2, 1),
];

pub(crate) struct Ditherer {
    palette: Vec<[f32; 3]>,
    perceptual: Vec<Oklab>,
    cube_root: CubeRoot,
    errors: [Vec<[f32; 3]>; 3],
    row: u32,
}

impl Ditherer {
    pub(crate) fn new(palette: &[LinearRgb], width: u32) -> Self {
        let padded = width as usize + 2 * PAD;
        Self {
            palette: palette.iter().map(|color| color.0).collect(),
            perceptual: palette.iter().map(|color| color.to_oklab()).collect(),
            cube_root: CubeRoot::new(),
            errors: std::array::from_fn(|_| vec![[0.0; 3]; padded]),
            row: 0,
        }
    }

    pub(crate) fn dither_row(&mut self, pixels: &[f32], indices: &mut [u8]) {
        let width = indices.len();
        let reverse = self.row % 2 == 1;
        for step in 0..width {
            let x = if reverse { width - 1 - step } else { step };
            let pixel = [pixels[x * 3], pixels[x * 3 + 1], pixels[x * 3 + 2]];
            indices[x] = self.diffused(pixel, x + PAD, reverse) as u8;
        }
        self.errors.rotate_left(1);
        self.errors[2].fill([0.0; 3]);
        self.row += 1;
    }

    fn diffused(&mut self, pixel: [f32; 3], slot: usize, reverse: bool) -> usize {
        let error = self.errors[0][slot];
        let target = [0, 1, 2].map(|channel| {
            (pixel[channel] + error[channel]).clamp(-ERROR_LIMIT, 1.0 + ERROR_LIMIT)
        });
        let index = self.nearest(target);
        let residual = [0, 1, 2].map(|channel| target[channel] - self.palette[index][channel]);
        self.spread(residual, slot, reverse);
        index
    }

    fn nearest(&self, target: [f32; 3]) -> usize {
        let target = LinearRgb(target).to_oklab_approx(&self.cube_root);
        (0..self.perceptual.len())
            .min_by(|&a, &b| {
                target
                    .distance_squared(self.perceptual[a])
                    .total_cmp(&target.distance_squared(self.perceptual[b]))
            })
            .unwrap_or(0)
    }

    fn spread(&mut self, residual: [f32; 3], slot: usize, reverse: bool) {
        for (dx, dy, share) in STUCKI {
            let column = if reverse {
                slot.wrapping_add_signed(-dx)
            } else {
                slot.wrapping_add_signed(dx)
            };
            let weight = f32::from(share) / STUCKI_DIVISOR;
            let cell = &mut self.errors[dy][column];
            for (value, residual) in cell.iter_mut().zip(residual) {
                *value += residual * weight;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ink, Panel};

    fn dither(colour: [f32; 3], width: u32, height: u32) -> Vec<u8> {
        let profile = Panel::Spectra6In13_3.profile();
        let mut ditherer = Ditherer::new(profile.adapted_palette(), width);
        let row: Vec<f32> = (0..width).flat_map(|_| colour).collect();
        let mut out = Vec::new();
        for _ in 0..height {
            let mut indices = vec![0; width as usize];
            ditherer.dither_row(&row, &mut indices);
            out.extend(indices);
        }
        out
    }

    #[test]
    fn palette_colours_reproduce_exactly() {
        let profile = Panel::Spectra6In13_3.profile();
        for (index, colour) in profile.adapted_palette().iter().enumerate() {
            let indices = dither(colour.0, 16, 4);
            assert!(indices.iter().all(|&i| i as usize == index), "{index}");
        }
    }

    #[test]
    fn mean_reflectance_matches_target() {
        let profile = Panel::Spectra6In13_3.profile();
        let palette = profile.adapted_palette();
        let white = profile.index_of(Ink::White).unwrap();
        let black = profile.index_of(Ink::Black).unwrap();
        let level = (palette[white].luminance() + palette[black].luminance()) / 2.0;
        let grey = [0, 1, 2].map(|c| (palette[white].0[c] + palette[black].0[c]) / 2.0);
        let indices = dither(grey, 64, 64);
        let mean: f32 = indices
            .iter()
            .map(|&index| palette[index as usize].luminance())
            .sum::<f32>()
            / indices.len() as f32;
        assert!((mean - level).abs() < 0.03, "{mean} vs {level}");
    }

    #[test]
    fn serpentine_alternates_direction() {
        let profile = Panel::Spectra6In13_3.profile();
        let mut ditherer = Ditherer::new(profile.adapted_palette(), 4);
        let mut indices = [0; 4];
        ditherer.dither_row(&[0.5; 12], &mut indices);
        assert_eq!(ditherer.row, 1);
        assert!(
            ditherer.errors[0]
                .iter()
                .any(|error| error.iter().any(|&v| v != 0.0))
        );
        ditherer.dither_row(&[0.5; 12], &mut indices);
        assert_eq!(ditherer.row, 2);
    }
}
