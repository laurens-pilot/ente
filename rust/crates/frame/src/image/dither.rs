use super::{
    Halftone, InkChoice, Precision, RenderOptions,
    mixing::{Mix, Mixing},
};
use crate::color::{CubeRoot, LinearRgb, Oklab};

const PAD: usize = 2;
const TRACE_SHARE: f32 = 0.01;

#[derive(Clone, Copy, Debug)]
struct Tap {
    dx: isize,
    dy: usize,
    weight: f32,
}

fn taps(halftone: Halftone) -> Vec<Tap> {
    let (divisor, spread): (f32, &[(isize, usize, u8)]) = match halftone {
        Halftone::FloydSteinberg => (16.0, &[(1, 0, 7), (-1, 1, 3), (0, 1, 5), (1, 1, 1)]),
        Halftone::JarvisJudiceNinke => (
            48.0,
            &[
                (1, 0, 7),
                (2, 0, 5),
                (-2, 1, 3),
                (-1, 1, 5),
                (0, 1, 7),
                (1, 1, 5),
                (2, 1, 3),
                (-2, 2, 1),
                (-1, 2, 3),
                (0, 2, 5),
                (1, 2, 3),
                (2, 2, 1),
            ],
        ),
        Halftone::Stucki => (
            42.0,
            &[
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
            ],
        ),
        Halftone::Sierra => (
            32.0,
            &[
                (1, 0, 5),
                (2, 0, 3),
                (-2, 1, 2),
                (-1, 1, 4),
                (0, 1, 5),
                (1, 1, 4),
                (2, 1, 2),
                (-1, 2, 2),
                (0, 2, 3),
                (1, 2, 2),
            ],
        ),
        Halftone::SierraLite => (4.0, &[(1, 0, 2), (-1, 1, 1), (0, 1, 1)]),
        Halftone::Atkinson => (
            8.0,
            &[
                (1, 0, 1),
                (2, 0, 1),
                (-1, 1, 1),
                (0, 1, 1),
                (1, 1, 1),
                (0, 2, 1),
            ],
        ),
    };
    spread
        .iter()
        .map(|&(dx, dy, share)| Tap {
            dx,
            dy,
            weight: f32::from(share) / divisor,
        })
        .collect()
}

pub(crate) struct Ditherer {
    palette: Vec<[f32; 3]>,
    perceptual: Vec<Oklab>,
    mixing: Option<Mixing>,
    taps: Vec<Tap>,
    options: RenderOptions,
    cube_root: CubeRoot,
    errors: [Vec<[f32; 3]>; 3],
    row: u32,
}

impl Ditherer {
    pub(crate) fn new(palette: &[LinearRgb], width: u32, options: RenderOptions) -> Self {
        let padded = width as usize + 2 * PAD;
        Self {
            palette: palette.iter().map(|color| color.0).collect(),
            perceptual: palette.iter().map(|color| color.to_oklab()).collect(),
            mixing: Mixing::new(palette),
            taps: taps(options.halftone),
            options,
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
        let (index, target) = match (&self.mixing, self.options.ink_choice) {
            (Some(mixing), InkChoice::Balanced) => self.balanced(mixing, pixel, error),
            _ => {
                let target = self.limited(add(pixel, error));
                (self.nearest(target, 0..self.palette.len() as u8), target)
            }
        };
        let residual = sub(target, self.palette[index]);
        self.spread(residual, slot, reverse);
        index
    }

    fn balanced(&self, mixing: &Mixing, pixel: [f32; 3], error: [f32; 3]) -> (usize, [f32; 3]) {
        let mix = mixing.decompose(pixel).without_traces(TRACE_SHARE);
        let target = self.limited(add(mixing.blend(&mix), error));
        (most_owed(mixing, &mix, target), target)
    }

    fn limited(&self, colour: [f32; 3]) -> [f32; 3] {
        let limit = self.options.error_limit;
        colour.map(|value| value.clamp(-limit, 1.0 + limit))
    }

    fn nearest(&self, target: [f32; 3], candidates: impl Iterator<Item = u8>) -> usize {
        let target = match self.options.precision {
            Precision::Exact => LinearRgb(target).to_oklab(),
            Precision::Table(_) => LinearRgb(target).to_oklab_approx(&self.cube_root),
        };
        let weight = self.options.chroma_weight;
        candidates
            .map(usize::from)
            .min_by(|&a, &b| {
                target
                    .weighted_distance_squared(self.perceptual[a], weight)
                    .total_cmp(&target.weighted_distance_squared(self.perceptual[b], weight))
            })
            .unwrap_or(0)
    }

    fn spread(&mut self, residual: [f32; 3], slot: usize, reverse: bool) {
        for tap in &self.taps {
            let column = if reverse {
                slot.wrapping_add_signed(-tap.dx)
            } else {
                slot.wrapping_add_signed(tap.dx)
            };
            let cell = &mut self.errors[tap.dy][column];
            for (value, residual) in cell.iter_mut().zip(residual) {
                *value += residual * tap.weight;
            }
        }
    }
}

fn most_owed(mixing: &Mixing, mix: &Mix, target: [f32; 3]) -> usize {
    let owed = mixing.weights_in(mix.cell, target);
    mix.inks()
        .iter()
        .copied()
        .max_by(|&a, &b| owed.share_of(a).total_cmp(&owed.share_of(b)))
        .map_or(0, usize::from)
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Panel, panel::Ink};

    fn dither(colour: [f32; 3], width: u32, height: u32, options: RenderOptions) -> Vec<u8> {
        let profile = Panel::Spectra6In13_3.profile();
        let mut ditherer = Ditherer::new(profile.adapted_palette(), width, options);
        let row: Vec<f32> = (0..width).flat_map(|_| colour).collect();
        let mut out = Vec::new();
        for _ in 0..height {
            let mut indices = vec![0; width as usize];
            ditherer.dither_row(&row, &mut indices);
            out.extend(indices);
        }
        out
    }

    fn variants() -> Vec<RenderOptions> {
        let halftones = [
            Halftone::FloydSteinberg,
            Halftone::JarvisJudiceNinke,
            Halftone::Stucki,
            Halftone::Sierra,
            Halftone::SierraLite,
            Halftone::Atkinson,
        ];
        let choices = [InkChoice::Nearest, InkChoice::Balanced];
        halftones
            .into_iter()
            .flat_map(|halftone| {
                choices.into_iter().map(move |ink_choice| RenderOptions {
                    halftone,
                    ink_choice,
                    ..RenderOptions::default()
                })
            })
            .collect()
    }

    #[test]
    fn palette_colours_reproduce_exactly() {
        let profile = Panel::Spectra6In13_3.profile();
        for options in variants() {
            for (index, colour) in profile.adapted_palette().iter().enumerate() {
                let indices = dither(colour.0, 16, 4, options);
                assert!(
                    indices.iter().all(|&i| i as usize == index),
                    "{options:?} {index}"
                );
            }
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
        for options in variants()
            .into_iter()
            .filter(|options| options.halftone != Halftone::Atkinson)
        {
            let indices = dither(grey, 64, 64, options);
            let mean: f32 = indices
                .iter()
                .map(|&index| palette[index as usize].luminance())
                .sum::<f32>()
                / indices.len() as f32;
            assert!((mean - level).abs() < 0.03, "{options:?} {mean} vs {level}");
        }
    }

    #[test]
    fn balanced_greys_use_only_black_and_white() {
        let profile = Panel::Spectra6In13_3.profile();
        let palette = profile.adapted_palette();
        let neutral = [Ink::Black, Ink::White].map(|ink| profile.index_of(ink).unwrap() as u8);
        let black = palette[neutral[0] as usize].0;
        for options in variants()
            .into_iter()
            .filter(|options| options.ink_choice != InkChoice::Nearest)
        {
            for level in [0.2, 0.45, 0.7] {
                let grey = black.map(|value| value + level * (1.0 - value));
                let indices = dither(grey, 48, 48, options);
                assert!(
                    indices.iter().all(|index| neutral.contains(index)),
                    "{options:?} {level}"
                );
            }
        }
    }

    #[test]
    fn serpentine_alternates_direction() {
        let profile = Panel::Spectra6In13_3.profile();
        let mut ditherer = Ditherer::new(profile.adapted_palette(), 4, RenderOptions::default());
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
