use super::GamutMapping;
use crate::color::{LinearRgb, Oklab};

const PLANE_TOLERANCE: f32 = 1e-5;
const HUE_SEARCH_STEPS: usize = 20;

struct Face {
    normal: [f32; 3],
    offset: f32,
    corners: [usize; 3],
}

pub(crate) struct Gamut {
    points: Vec<[f32; 3]>,
    faces: Vec<Face>,
    edges: Vec<(usize, usize)>,
    mapping: GamutMapping,
}

impl Gamut {
    pub(crate) fn new(palette: &[LinearRgb], mapping: GamutMapping) -> Self {
        let points: Vec<[f32; 3]> = palette.iter().map(|color| color.0).collect();
        let mut faces = Vec::new();
        for i in 0..points.len() {
            for j in i + 1..points.len() {
                for k in j + 1..points.len() {
                    if let Some(face) = hull_face(&points, [i, j, k]) {
                        faces.push(face);
                    }
                }
            }
        }
        let mut edges = Vec::new();
        for i in 0..points.len() {
            for j in i + 1..points.len() {
                let on_hull = faces.is_empty()
                    || faces
                        .iter()
                        .any(|face| face.corners.contains(&i) && face.corners.contains(&j));
                if on_hull {
                    edges.push((i, j));
                }
            }
        }
        Self {
            points,
            faces,
            edges,
            mapping,
        }
    }

    pub(crate) fn map(&self, pixel: &mut [f32]) {
        let target = [pixel[0], pixel[1], pixel[2]];
        if self.contains(target) {
            return;
        }
        let mapped = match self.mapping {
            GamutMapping::KeepHue if !self.faces.is_empty() => self.keeping_hue(target),
            _ => self.nearest(target),
        };
        pixel[..3].copy_from_slice(&mapped);
    }

    fn contains(&self, point: [f32; 3]) -> bool {
        !self.faces.is_empty()
            && self
                .faces
                .iter()
                .all(|face| face.outside(point) <= PLANE_TOLERANCE)
    }

    fn keeping_hue(&self, target: [f32; 3]) -> [f32; 3] {
        let anchor = self.grey_like(target);
        let (from, to) = (LinearRgb(anchor).to_oklab(), LinearRgb(target).to_oklab());
        let (mut inside, mut outside) = (0.0, 1.0);
        for _ in 0..HUE_SEARCH_STEPS {
            let middle = 0.5 * (inside + outside);
            if self.contains(blend(from, to, middle).to_linear_rgb().0) {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        let mapped = blend(from, to, inside).to_linear_rgb().0;
        if self.contains(mapped) {
            mapped
        } else {
            anchor
        }
    }

    fn grey_like(&self, target: [f32; 3]) -> [f32; 3] {
        let luminance = |point: [f32; 3]| LinearRgb(point).luminance();
        let darkest = self.extreme(|a, b| luminance(*a).total_cmp(&luminance(*b)));
        let brightest = self.extreme(|a, b| luminance(*b).total_cmp(&luminance(*a)));
        let span = luminance(brightest) - luminance(darkest);
        let t = ((luminance(target) - luminance(darkest)) / span).clamp(0.0, 1.0);
        [0, 1, 2].map(|channel| darkest[channel] + t * (brightest[channel] - darkest[channel]))
    }

    fn extreme(&self, order: impl Fn(&[f32; 3], &[f32; 3]) -> std::cmp::Ordering) -> [f32; 3] {
        self.points
            .iter()
            .copied()
            .min_by(order)
            .unwrap_or([0.0; 3])
    }

    fn nearest(&self, target: [f32; 3]) -> [f32; 3] {
        let faces = self
            .faces
            .iter()
            .filter(|face| face.outside(target) > PLANE_TOLERANCE)
            .filter_map(|face| face.projection(target, &self.points));
        let edges = self
            .edges
            .iter()
            .map(|&(a, b)| closest_on_segment(target, self.points[a], self.points[b]));
        let closest = faces
            .chain(edges)
            .chain(self.points.iter().copied())
            .min_by(|a, b| distance(*a, target).total_cmp(&distance(*b, target)));
        closest.unwrap_or(target)
    }
}

fn blend(from: Oklab, to: Oklab, t: f32) -> Oklab {
    Oklab {
        l: from.l + t * (to.l - from.l),
        a: from.a + t * (to.a - from.a),
        b: from.b + t * (to.b - from.b),
    }
}

impl Face {
    fn outside(&self, point: [f32; 3]) -> f32 {
        dot(self.normal, point) - self.offset
    }

    fn projection(&self, point: [f32; 3], points: &[[f32; 3]]) -> Option<[f32; 3]> {
        let height = self.outside(point);
        let projected = [0, 1, 2].map(|channel| point[channel] - height * self.normal[channel]);
        let [a, b, c] = self.corners.map(|corner| points[corner]);
        let (v0, v1, v2) = (sub(b, a), sub(c, a), sub(projected, a));
        let (d00, d01, d11) = (dot(v0, v0), dot(v0, v1), dot(v1, v1));
        let (d20, d21) = (dot(v2, v0), dot(v2, v1));
        let denominator = d00 * d11 - d01.powi(2);
        if denominator.abs() < 1e-12 {
            return None;
        }
        let v = (d11 * d20 - d01 * d21) / denominator;
        let w = (d00 * d21 - d01 * d20) / denominator;
        (v >= 0.0 && w >= 0.0 && v + w <= 1.0).then_some(projected)
    }
}

fn hull_face(points: &[[f32; 3]], corners: [usize; 3]) -> Option<Face> {
    let [i, j, k] = corners;
    let normal = cross(sub(points[j], points[i]), sub(points[k], points[i]));
    let length = dot(normal, normal).sqrt();
    if length < 1e-6 {
        return None;
    }
    let normal = normal.map(|value| value / length);
    let offset = dot(normal, points[i]);
    let (mut above, mut below) = (false, false);
    for point in points {
        let distance = dot(normal, *point) - offset;
        above |= distance > PLANE_TOLERANCE;
        below |= distance < -PLANE_TOLERANCE;
    }
    match (above, below) {
        (false, true) => Some(Face {
            normal,
            offset,
            corners,
        }),
        (true, false) => Some(Face {
            normal: normal.map(|value| -value),
            offset: -offset,
            corners,
        }),
        _ => None,
    }
}

fn closest_on_segment(point: [f32; 3], a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let direction = sub(b, a);
    let length = dot(direction, direction);
    let t = if length > 0.0 {
        (dot(sub(point, a), direction) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [0, 1, 2].map(|channel| a[channel] + t * direction[channel])
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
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
    use crate::Panel;

    fn inside(gamut: &Gamut, point: [f32; 3]) -> bool {
        gamut.faces.iter().all(|face| face.outside(point) <= 1e-4)
    }

    #[test]
    fn keeps_colours_the_panel_can_mix() {
        let profile = Panel::Spectra6In13_3.profile();
        let gamut = Gamut::new(profile.adapted_palette(), GamutMapping::Nearest);
        assert!(gamut.faces.len() >= 4);
        let palette = profile.adapted_palette();
        let mix = [0, 1, 2].map(|c| (palette[1].0[c] + palette[2].0[c] + palette[3].0[c]) / 3.0);
        for point in palette.iter().map(|color| color.0).chain([mix]) {
            let mut pixel = point;
            gamut.map(&mut pixel);
            assert_eq!(pixel, point);
        }
    }

    #[test]
    fn projects_out_of_gamut_colours_to_the_nearest_mix() {
        let profile = Panel::Spectra6In13_3.profile();
        let gamut = Gamut::new(profile.adapted_palette(), GamutMapping::Nearest);
        for target in [
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 0.96, 0.08],
        ] {
            let mut pixel = target;
            gamut.map(&mut pixel);
            assert!(inside(&gamut, pixel), "{target:?} -> {pixel:?}");
            let gap = distance(pixel, target);
            for point in &gamut.points {
                assert!(gap <= distance(*point, target) + 1e-6);
            }
        }
    }

    #[test]
    fn bright_yellow_stays_on_the_yellow_white_edge() {
        let profile = Panel::Spectra6In13_3.profile();
        let gamut = Gamut::new(profile.adapted_palette(), GamutMapping::Nearest);
        let mut pixel = [1.0, 0.96, 0.08];
        gamut.map(&mut pixel);
        assert!(pixel[2] < 0.2, "{pixel:?}");
    }

    #[test]
    fn keeping_hue_lands_inside_with_the_same_hue() {
        let profile = Panel::Spectra6In13_3.profile();
        let gamut = Gamut::new(profile.adapted_palette(), GamutMapping::KeepHue);
        for target in [[0.0, 0.3, 1.0], [0.9, 0.1, 0.6], [0.2, 0.9, 0.3]] {
            let mut pixel = target;
            gamut.map(&mut pixel);
            assert!(inside(&gamut, pixel), "{target:?} -> {pixel:?}");
            let (before, after) = (LinearRgb(target).to_oklab(), LinearRgb(pixel).to_oklab());
            let turn = before.a * after.b - before.b * after.a;
            let along = before.a * after.a + before.b * after.b;
            assert!(turn.atan2(along).abs() < 0.2, "{target:?} -> {pixel:?}");
        }
    }

    #[test]
    fn two_colour_panels_map_to_the_grey_axis() {
        let profile = Panel::Mono4In26.profile();
        let gamut = Gamut::new(profile.adapted_palette(), GamutMapping::Nearest);
        assert!(gamut.faces.is_empty());
        let mut pixel = [0.8, 0.1, 0.1];
        gamut.map(&mut pixel);
        assert!((pixel[0] - pixel[1]).abs() < 1e-5 && (pixel[1] - pixel[2]).abs() < 1e-5);
    }
}
