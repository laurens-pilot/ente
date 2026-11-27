use crate::color::LinearRgb;

const INSIDE_TOLERANCE: f32 = 1e-4;
const DEGENERATE_VOLUME: f32 = 1e-9;
const SPHERE_TOLERANCE: f32 = 1e-7;
const CHROMA_SPREAD: f32 = 3.0;
const VOLUME_TOLERANCE: f32 = 1e-5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mix {
    pub(crate) inks: [u8; 4],
    pub(crate) weights: [f32; 4],
    pub(crate) len: usize,
    pub(crate) cell: usize,
}

impl Mix {
    pub(crate) fn inks(&self) -> &[u8] {
        &self.inks[..self.len]
    }

    pub(crate) fn weights(&self) -> &[f32] {
        &self.weights[..self.len]
    }

    pub(crate) fn share_of(&self, ink: u8) -> f32 {
        self.inks()
            .iter()
            .position(|&candidate| candidate == ink)
            .map_or(f32::NEG_INFINITY, |slot| self.weights[slot])
    }

    fn floor(&self) -> f32 {
        self.weights().iter().copied().fold(f32::INFINITY, f32::min)
    }

    fn normalised(mut self) -> Self {
        for weight in &mut self.weights[..self.len] {
            *weight = weight.max(0.0);
        }
        let total: f32 = self.weights().iter().sum();
        for weight in &mut self.weights[..self.len] {
            *weight /= total;
        }
        self
    }

    pub(crate) fn without_traces(self, min_share: f32) -> Self {
        let mut kept = Self {
            inks: [0; 4],
            weights: [0.0; 4],
            len: 0,
            cell: self.cell,
        };
        for (&ink, &weight) in self.inks().iter().zip(self.weights()) {
            if weight >= min_share {
                kept.inks[kept.len] = ink;
                kept.weights[kept.len] = weight;
                kept.len += 1;
            }
        }
        if kept.len == 0 {
            self
        } else {
            kept.normalised()
        }
    }
}

struct Cell {
    inks: [u8; 4],
    len: usize,
    origin: [f32; 3],
    inverse: [[f32; 3]; 3],
}

impl Cell {
    fn mix(&self, colour: [f32; 3], cell: usize) -> Mix {
        let offset = sub(colour, self.origin);
        let tail = self.inverse.map(|row| dot(row, offset));
        let mut weights = [0.0; 4];
        weights[1..self.len].copy_from_slice(&tail[..self.len - 1]);
        weights[0] = 1.0 - weights[1..].iter().sum::<f32>();
        Mix {
            inks: self.inks,
            weights,
            len: self.len,
            cell,
        }
    }
}

pub(crate) struct Mixing {
    palette: Vec<[f32; 3]>,
    cells: Vec<Cell>,
}

impl Mixing {
    pub(crate) fn new(palette: &[LinearRgb]) -> Option<Self> {
        let palette: Vec<[f32; 3]> = palette.iter().map(|colour| colour.0).collect();
        let cells = match palette.len() {
            2 => vec![segment(&palette)],
            count if count >= 4 => tetrahedra(&palette),
            _ => Vec::new(),
        };
        (!cells.is_empty()).then_some(Self { palette, cells })
    }

    pub(crate) fn decompose(&self, colour: [f32; 3]) -> Mix {
        let mut closest = self.cells[0].mix(colour, 0);
        for (index, cell) in self.cells.iter().enumerate() {
            let mix = cell.mix(colour, index);
            if mix.floor() >= -INSIDE_TOLERANCE {
                return mix.normalised();
            }
            if mix.floor() > closest.floor() {
                closest = mix;
            }
        }
        closest.normalised()
    }

    pub(crate) fn weights_in(&self, cell: usize, colour: [f32; 3]) -> Mix {
        self.cells[cell].mix(colour, cell)
    }

    pub(crate) fn blend(&self, mix: &Mix) -> [f32; 3] {
        let mut colour = [0.0; 3];
        for (&ink, &weight) in mix.inks().iter().zip(mix.weights()) {
            for (value, ink) in colour.iter_mut().zip(self.palette[ink as usize]) {
                *value += weight * ink;
            }
        }
        colour
    }
}

fn segment(palette: &[[f32; 3]]) -> Cell {
    let direction = sub(palette[1], palette[0]);
    let length = dot(direction, direction).max(DEGENERATE_VOLUME);
    Cell {
        inks: [0, 1, 0, 0],
        len: 2,
        origin: palette[0],
        inverse: [direction.map(|value| value / length), [0.0; 3], [0.0; 3]],
    }
}

fn tetrahedra(palette: &[[f32; 3]]) -> Vec<Cell> {
    let delaunay = delaunay(palette, &linear_spread(palette));
    let fan = neutral_fan(palette);
    if !fan.is_empty() && (volume(&fan) - volume(&delaunay)).abs() < VOLUME_TOLERANCE {
        fan
    } else {
        delaunay
    }
}

fn neutral_fan(palette: &[[f32; 3]]) -> Vec<Cell> {
    let luminance = |index: &usize| LinearRgb(palette[*index]).luminance();
    let indices = 0..palette.len();
    let (Some(black), Some(white)) = (
        indices
            .clone()
            .min_by(|a, b| luminance(a).total_cmp(&luminance(b))),
        indices
            .clone()
            .max_by(|a, b| luminance(a).total_cmp(&luminance(b))),
    ) else {
        return Vec::new();
    };
    let axis = sub(palette[white], palette[black]);
    let across = cross(
        axis,
        if axis[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        },
    );
    let beyond = cross(axis, across);
    let angle = |index: usize| {
        let offset = sub(palette[index], palette[black]);
        dot(offset, beyond).atan2(dot(offset, across))
    };
    let mut hues: Vec<usize> = indices
        .filter(|&index| index != black && index != white)
        .collect();
    hues.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)));
    let mut cells: Vec<Cell> = Vec::new();
    for (slot, &hue) in hues.iter().enumerate() {
        let next = hues[(slot + 1) % hues.len()];
        let mut corners = [black, white, hue, next];
        corners.sort_unstable();
        if cells
            .iter()
            .any(|cell| cell.inks == corners.map(|corner| corner as u8))
        {
            continue;
        }
        if let Some(cell) = cell(palette, corners) {
            cells.push(cell);
        }
    }
    cells
}

fn delaunay(palette: &[[f32; 3]], spread: &[[f32; 3]]) -> Vec<Cell> {
    let mut cells = Vec::new();
    let count = palette.len();
    for a in 0..count {
        for b in a + 1..count {
            for c in b + 1..count {
                for d in c + 1..count {
                    let corners = [a, b, c, d];
                    if is_delaunay(spread, corners)
                        && let Some(cell) = cell(palette, corners)
                    {
                        cells.push(cell);
                    }
                }
            }
        }
    }
    cells
}

fn volume(cells: &[Cell]) -> f32 {
    cells
        .iter()
        .map(|cell| 1.0 / determinant(cell.inverse).abs())
        .sum()
}

fn determinant(matrix: [[f32; 3]; 3]) -> f32 {
    dot(matrix[0], cross(matrix[1], matrix[2]))
}

fn linear_spread(palette: &[[f32; 3]]) -> Vec<[f32; 3]> {
    palette
        .iter()
        .map(|&[r, g, b]| {
            [
                0.2126 * r + 0.7152 * g + 0.0722 * b,
                CHROMA_SPREAD * (r - g),
                CHROMA_SPREAD * (0.5 * (r + g) - b),
            ]
        })
        .collect()
}

fn is_delaunay(points: &[[f32; 3]], corners: [usize; 4]) -> bool {
    let [a, b, c, d] = corners.map(|corner| points[corner]);
    let rows = [b, c, d].map(|point| sub(point, a).map(|value| 2.0 * value));
    let lifted = [b, c, d].map(|point| dot(point, point) - dot(a, a));
    let Some(inverse) = invert(rows) else {
        return false;
    };
    let centre = inverse.map(|row| dot(row, lifted));
    let radius = distance_squared(a, centre);
    points
        .iter()
        .enumerate()
        .filter(|(index, _)| !corners.contains(index))
        .all(|(_, &point)| distance_squared(point, centre) >= radius - SPHERE_TOLERANCE)
}

fn cell(palette: &[[f32; 3]], corners: [usize; 4]) -> Option<Cell> {
    let origin = palette[corners[0]];
    let edges = [1, 2, 3].map(|slot| sub(palette[corners[slot]], origin));
    let columns = [0, 1, 2].map(|row| edges.map(|edge| edge[row]));
    Some(Cell {
        inks: corners.map(|corner| corner as u8),
        len: 4,
        origin,
        inverse: invert(columns)?,
    })
}

fn invert(matrix: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    let [r0, r1, r2] = matrix;
    let cofactors = [cross(r1, r2), cross(r2, r0), cross(r0, r1)];
    let determinant = dot(r0, cofactors[0]);
    if determinant.abs() < DEGENERATE_VOLUME {
        return None;
    }
    Some([0, 1, 2].map(|row| cofactors.map(|column| column[row] / determinant)))
}

fn distance_squared(a: [f32; 3], b: [f32; 3]) -> f32 {
    let difference = sub(a, b);
    dot(difference, difference)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Panel,
        panel::{Ink, PanelProfile},
    };

    fn ink(profile: &PanelProfile, ink: Ink) -> u8 {
        profile.index_of(ink).unwrap() as u8
    }

    fn mixing(panel: Panel) -> (PanelProfile, Mixing) {
        let profile = panel.profile();
        let mixing = Mixing::new(profile.adapted_palette()).unwrap();
        (profile, mixing)
    }

    #[test]
    fn decompositions_reproduce_the_colour() {
        for panel in Panel::ALL {
            let (profile, mixing) = mixing(panel);
            let palette = profile.adapted_palette();
            let black = palette[ink(&profile, Ink::Black) as usize].0;
            for step in 0..=10 {
                let t = step as f32 / 10.0;
                let grey = black.map(|value| value + t * (1.0 - value));
                let mix = mixing.decompose(grey);
                assert!((mix.weights().iter().sum::<f32>() - 1.0).abs() < 1e-4);
                let blended = mixing.blend(&mix);
                assert!(distance_squared(blended, grey) < 1e-6, "{panel:?} {grey:?}");
            }
        }
    }

    #[test]
    fn greys_mix_from_black_and_white_only() {
        for panel in [Panel::Spectra6In13_3, Panel::Bwry2In9] {
            let (profile, mixing) = mixing(panel);
            let palette = profile.adapted_palette();
            let black = palette[ink(&profile, Ink::Black) as usize].0;
            let neutral = [ink(&profile, Ink::Black), ink(&profile, Ink::White)];
            for step in 1..10 {
                let t = step as f32 / 10.0;
                let grey = black.map(|value| value + t * (1.0 - value));
                let mix = mixing.decompose(grey).without_traces(0.01);
                assert!(
                    mix.inks().iter().all(|ink| neutral.contains(ink)),
                    "{panel:?} {mix:?}"
                );
            }
        }
    }

    #[test]
    fn skin_mixes_from_warm_inks() {
        let (profile, mixing) = mixing(Panel::Spectra6In13_3);
        let skin = [0.62, 0.42, 0.32];
        let mix = mixing.decompose(skin).without_traces(0.01);
        let cool = [ink(&profile, Ink::Blue), ink(&profile, Ink::Green)];
        assert!(mix.inks().iter().all(|ink| !cool.contains(ink)), "{mix:?}");
    }
}
