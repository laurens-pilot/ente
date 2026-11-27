use crate::color::{LinearRgb, Oklab};

const TARGET_MARGIN: f32 = 0.15;
const CHROMA_WEIGHT: f32 = 2.0;
const RIGHT: f32 = 7.0 / 16.0;
const BELOW_BEHIND: f32 = 3.0 / 16.0;
const BELOW: f32 = 5.0 / 16.0;
const BELOW_AHEAD: f32 = 1.0 / 16.0;

pub(crate) struct Ditherer {
    palette: Vec<[f32; 3]>,
    perceptual: Vec<Oklab>,
    current: Vec<[f32; 3]>,
    next: Vec<[f32; 3]>,
    row: u32,
}

impl Ditherer {
    pub(crate) fn new(palette: &[LinearRgb], width: u32) -> Self {
        let padded = width as usize + 2;
        Self {
            palette: palette.iter().map(|color| color.0).collect(),
            perceptual: palette.iter().map(|color| color.to_oklab()).collect(),
            current: vec![[0.0; 3]; padded],
            next: vec![[0.0; 3]; padded],
            row: 0,
        }
    }

    pub(crate) fn dither_row(&mut self, pixels: &[f32], indices: &mut [u8]) {
        let width = indices.len();
        let reverse = self.row % 2 == 1;
        for step in 0..width {
            let x = if reverse { width - 1 - step } else { step };
            let slot = x + 1;
            let error = self.current[slot];
            let target = [0, 1, 2].map(|channel| {
                (pixels[x * 3 + channel] + error[channel])
                    .clamp(-TARGET_MARGIN, 1.0 + TARGET_MARGIN)
            });
            let index = self.nearest(target);
            indices[x] = index as u8;
            let chosen = self.palette[index];
            let residual = [0, 1, 2].map(|channel| target[channel] - chosen[channel]);
            let (ahead, behind) = if reverse {
                (slot - 1, slot + 1)
            } else {
                (slot + 1, slot - 1)
            };
            for (channel, value) in residual.into_iter().enumerate() {
                self.current[ahead][channel] += value * RIGHT;
                self.next[behind][channel] += value * BELOW_BEHIND;
                self.next[slot][channel] += value * BELOW;
                self.next[ahead][channel] += value * BELOW_AHEAD;
            }
        }
        std::mem::swap(&mut self.current, &mut self.next);
        self.next.fill([0.0; 3]);
        self.row += 1;
    }

    fn nearest(&self, target: [f32; 3]) -> usize {
        let target = LinearRgb(target).to_oklab();
        self.perceptual
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                target
                    .weighted_distance_squared(**a, CHROMA_WEIGHT)
                    .total_cmp(&target.weighted_distance_squared(**b, CHROMA_WEIGHT))
            })
            .map_or(0, |(index, _)| index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Panel, panel::Ink};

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
            assert!(dither(colour.0, 16, 4).iter().all(|&i| i as usize == index));
        }
    }

    #[test]
    fn mean_reflectance_matches_target() {
        let profile = Panel::Spectra6In13_3.profile();
        let palette = profile.adapted_palette();
        let white = profile.index_of(Ink::White).unwrap();
        let black = profile.index_of(Ink::Black).unwrap();
        let level = (palette[white].luminance() + palette[black].luminance()) / 2.0;
        let indices = dither([level; 3], 64, 64);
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
            ditherer
                .current
                .iter()
                .any(|error| error.iter().any(|&v| v != 0.0))
        );
        ditherer.dither_row(&[0.5; 12], &mut indices);
        assert_eq!(ditherer.row, 2);
    }
}
