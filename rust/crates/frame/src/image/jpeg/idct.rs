use std::f64::consts::{FRAC_1_SQRT_2, PI};

use super::zigzag::NATURAL_ORDER;

const UNUSED: u8 = u8::MAX;
const LEVEL_SHIFT: f32 = 128.0;

#[derive(Clone, Copy)]
pub(super) struct Block([f32; 64]);

impl Default for Block {
    fn default() -> Self {
        Self([0.0; 64])
    }
}

impl Block {
    pub(super) fn clear(&mut self, size: usize) {
        self.0[..size * size].fill(0.0);
    }

    pub(super) fn get(&self, slot: usize) -> f32 {
        self.0[slot]
    }

    pub(super) fn set(&mut self, slot: usize, value: f32) {
        self.0[slot] = value;
    }
}

pub(super) struct Idct {
    size: usize,
    slots: [u8; 64],
    basis: [f32; 64],
}

impl Idct {
    pub(super) fn new(size: usize) -> Self {
        let mut slots = [UNUSED; 64];
        for (slot, &position) in slots.iter_mut().zip(&NATURAL_ORDER) {
            let (row, column) = (usize::from(position) / 8, usize::from(position) % 8);
            if row < size && column < size {
                *slot = (row * size + column) as u8;
            }
        }
        let mut basis = [0.0; 64];
        for sample in 0..size {
            for frequency in 0..size {
                let angle = (2 * sample + 1) as f64 * frequency as f64 * PI / (2 * size) as f64;
                basis[sample * size + frequency] = angle.cos() as f32;
            }
        }
        Self { size, slots, basis }
    }

    pub(super) fn slot(&self, zigzag: usize) -> Option<usize> {
        match self.slots[zigzag] {
            UNUSED => None,
            slot => Some(usize::from(slot)),
        }
    }

    pub(super) fn weights(&self, quantization: &[u16; 64]) -> Block {
        let normalise = |frequency: usize| if frequency == 0 { FRAC_1_SQRT_2 } else { 1.0 };
        let mut weights = Block::default();
        for row in 0..self.size {
            for column in 0..self.size {
                let factor = normalise(row) * normalise(column) / 4.0;
                weights.0[row * self.size + column] =
                    (f64::from(quantization[row * 8 + column]) * factor) as f32;
            }
        }
        weights
    }

    pub(super) fn inverse(&self, block: &Block, detailed: bool, out: &mut [u8], stride: usize) {
        let size = self.size;
        if !detailed {
            let value = to_sample(block.0[0]);
            for row in out.chunks_mut(stride).take(size) {
                row[..size].fill(value);
            }
            return;
        }
        let mut vertical = [0.0f32; 64];
        for y in 0..size {
            let weights = &self.basis[y * size..(y + 1) * size];
            for u in 0..size {
                vertical[y * size + u] = weights
                    .iter()
                    .enumerate()
                    .map(|(v, &weight)| weight * block.0[v * size + u])
                    .sum();
            }
        }
        for (y, row) in out.chunks_mut(stride).take(size).enumerate() {
            let line = &vertical[y * size..(y + 1) * size];
            for (x, sample) in row[..size].iter_mut().enumerate() {
                let weights = &self.basis[x * size..(x + 1) * size];
                *sample = to_sample(weights.iter().zip(line).map(|(w, t)| w * t).sum());
            }
        }
    }
}

fn to_sample(value: f32) -> u8 {
    (value + LEVEL_SHIFT + 0.5).clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forward(samples: &[[f64; 8]; 8], u: usize, v: usize) -> f64 {
        let normalise = |frequency: usize| if frequency == 0 { FRAC_1_SQRT_2 } else { 1.0 };
        let mut sum = 0.0;
        for (y, row) in samples.iter().enumerate() {
            for (x, &value) in row.iter().enumerate() {
                sum += (value - 128.0)
                    * ((2 * x + 1) as f64 * u as f64 * PI / 16.0).cos()
                    * ((2 * y + 1) as f64 * v as f64 * PI / 16.0).cos();
            }
        }
        sum * normalise(u) * normalise(v) / 4.0
    }

    fn reconstruct(samples: &[[f64; 8]; 8], size: usize) -> Vec<u8> {
        let idct = Idct::new(size);
        let weights = idct.weights(&[1; 64]);
        let mut block = Block::default();
        for v in 0..size {
            for u in 0..size {
                let slot = v * size + u;
                block.set(slot, forward(samples, u, v) as f32 * weights.get(slot));
            }
        }
        let mut out = vec![0; size * size];
        idct.inverse(&block, true, &mut out, size);
        out
    }

    #[test]
    fn full_size_inverse_reproduces_the_block() {
        let samples: [[f64; 8]; 8] =
            std::array::from_fn(|y| std::array::from_fn(|x| (x * 29 + y * 13) as f64 % 256.0));
        let out = reconstruct(&samples, 8);
        for (index, &value) in out.iter().enumerate() {
            let expected = samples[index / 8][index % 8];
            assert!((f64::from(value) - expected).abs() <= 1.0, "{index}");
        }
    }

    #[test]
    fn reduced_inverse_tracks_the_block_average() {
        let samples: [[f64; 8]; 8] = std::array::from_fn(|y| {
            std::array::from_fn(|x| 60.0 + 3.0 * x as f64 + 2.0 * y as f64)
        });
        for size in [1, 2, 4] {
            let out = reconstruct(&samples, size);
            let cell = 8 / size;
            for (index, &value) in out.iter().enumerate() {
                let (row, column) = (index / size, index % size);
                let mean: f64 = (0..cell)
                    .flat_map(|dy| (0..cell).map(move |dx| (dy, dx)))
                    .map(|(dy, dx)| samples[row * cell + dy][column * cell + dx])
                    .sum::<f64>()
                    / (cell * cell) as f64;
                assert!((f64::from(value) - mean).abs() <= 1.5, "{size} {index}");
            }
        }
    }

    #[test]
    fn maps_only_the_low_frequencies() {
        let idct = Idct::new(2);
        assert_eq!(idct.slot(0), Some(0));
        assert_eq!(idct.slot(1), Some(1));
        assert_eq!(idct.slot(2), Some(2));
        assert_eq!(idct.slot(4), Some(3));
        assert_eq!(idct.slot(3), None);
        assert_eq!(Idct::new(8).slot(63), Some(63));
    }
}
