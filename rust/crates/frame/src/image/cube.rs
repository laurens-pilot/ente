use crate::display::color::linear_to_srgb;

const ENCODE_STEPS: usize = 4096;

pub(crate) struct ColourCube {
    size: usize,
    nodes: Vec<[f32; 3]>,
    encode: Vec<f32>,
}

impl ColourCube {
    pub(crate) fn new(size: usize, map: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let size = size.max(2);
        let last = (size - 1) as f32;
        let decode = |index: usize| crate::display::color::srgb_to_linear(index as f32 / last);
        let mut nodes = Vec::with_capacity(size * size * size);
        for r in 0..size {
            for g in 0..size {
                for b in 0..size {
                    nodes.push(map([decode(r), decode(g), decode(b)]));
                }
            }
        }
        let encode = (0..=ENCODE_STEPS)
            .map(|step| linear_to_srgb(step as f32 / ENCODE_STEPS as f32) * last)
            .collect();
        Self {
            size,
            nodes,
            encode,
        }
    }

    pub(crate) fn apply(&self, pixel: &mut [f32]) {
        let coordinates = [0, 1, 2].map(|channel| self.coordinate(pixel[channel]));
        let mut corner = 0;
        let mut order = [(0usize, 0.0f32); 3];
        for (axis, coordinate) in coordinates.into_iter().enumerate() {
            let base = (coordinate as usize).min(self.size - 2);
            corner += base * self.stride(axis);
            order[axis] = (axis, coordinate - base as f32);
        }
        order.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let mut previous = self.nodes[corner];
        let mut value = previous;
        for (axis, fraction) in order {
            corner += self.stride(axis);
            let next = self.nodes[corner];
            for channel in 0..3 {
                value[channel] += fraction * (next[channel] - previous[channel]);
            }
            previous = next;
        }
        pixel[..3].copy_from_slice(&value);
    }

    fn coordinate(&self, linear: f32) -> f32 {
        let step = (linear.clamp(0.0, 1.0) * ENCODE_STEPS as f32 + 0.5) as usize;
        self.encode[step.min(ENCODE_STEPS)]
    }

    fn stride(&self, axis: usize) -> usize {
        match axis {
            0 => self.size * self.size,
            1 => self.size,
            _ => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_survives_the_table() {
        let cube = ColourCube::new(17, |rgb| rgb);
        for rgb in [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.2, 0.5, 0.9],
            [0.9, 0.01, 0.3],
        ] {
            let mut pixel = rgb;
            cube.apply(&mut pixel);
            for (value, expected) in pixel.iter().zip(rgb) {
                assert!((value - expected).abs() < 0.01, "{rgb:?} {pixel:?}");
            }
        }
    }

    #[test]
    fn nodes_are_hit_exactly() {
        let cube = ColourCube::new(5, |[r, g, b]| [g, b, r * r]);
        let node = crate::display::color::srgb_to_linear(0.5);
        let mut pixel = [node, 1.0, 0.0];
        cube.apply(&mut pixel);
        assert!((pixel[0] - 1.0).abs() < 1e-3 && pixel[1].abs() < 1e-3);
        assert!((pixel[2] - node * node).abs() < 1e-3, "{pixel:?}");
    }
}
