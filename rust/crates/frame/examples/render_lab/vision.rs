const XYZ_FROM_LINEAR_SRGB: [[f32; 3]; 3] = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175],
    [0.019_333_9, 0.119_192, 0.950_304_1],
];

const OPPONENT_FROM_XYZ: [[f32; 3]; 3] = [
    [0.279, 0.72, -0.107],
    [-0.449, 0.29, -0.077],
    [0.086, -0.59, 0.501],
];

const LUMINANCE_CHANNEL: &[(f32, f32)] = &[(1.003_27, 0.05), (0.114_416, 0.225), (-0.117_686, 7.0)];
const RED_GREEN_CHANNEL: &[(f32, f32)] = &[(0.616_725, 0.0685), (0.383_275, 0.826)];
const BLUE_YELLOW_CHANNEL: &[(f32, f32)] = &[(0.567_885, 0.0920), (0.432_115, 0.6451)];

pub struct Viewing {
    pub pixels_per_degree: f32,
}

impl Viewing {
    pub fn new(pixels_per_inch: f32, distance_metres: f32) -> Self {
        let millimetres_per_degree = distance_metres * 1000.0 * 1f32.to_radians().tan();
        Self {
            pixels_per_degree: pixels_per_inch / 25.4 * millimetres_per_degree,
        }
    }
}

pub struct LabImage {
    pub width: usize,
    pub height: usize,
    pub lab: Vec<[f32; 3]>,
}

pub fn perceived(linear: &[[f32; 3]], width: usize, height: usize, viewing: &Viewing) -> LabImage {
    let opponent: Vec<[f32; 3]> = linear
        .iter()
        .map(|&rgb| apply(OPPONENT_FROM_XYZ, apply(XYZ_FROM_LINEAR_SRGB, rgb)))
        .collect();
    let mut planes: Vec<Vec<f32>> = (0..3)
        .map(|channel| opponent.iter().map(|pixel| pixel[channel]).collect())
        .collect();
    for (plane, channel) in
        planes
            .iter_mut()
            .zip([LUMINANCE_CHANNEL, RED_GREEN_CHANNEL, BLUE_YELLOW_CHANNEL])
    {
        *plane = filtered(plane, width, height, channel, viewing);
    }
    let back = inverse(mul(OPPONENT_FROM_XYZ, XYZ_FROM_LINEAR_SRGB));
    let white = apply(XYZ_FROM_LINEAR_SRGB, [1.0; 3]);
    let lab = (0..width * height)
        .map(|index| {
            let rgb = apply(back, [planes[0][index], planes[1][index], planes[2][index]]);
            lab_of(apply(XYZ_FROM_LINEAR_SRGB, rgb), white)
        })
        .collect();
    LabImage { width, height, lab }
}

fn filtered(
    plane: &[f32],
    width: usize,
    height: usize,
    components: &[(f32, f32)],
    viewing: &Viewing,
) -> Vec<f32> {
    let mut sum = vec![0.0; plane.len()];
    for &(weight, spread) in components {
        let sigma = spread * viewing.pixels_per_degree / std::f32::consts::SQRT_2;
        let blurred = gaussian(plane, width, height, sigma);
        for (total, value) in sum.iter_mut().zip(blurred) {
            *total += weight * value;
        }
    }
    sum
}

pub fn gaussian(plane: &[f32], width: usize, height: usize, sigma: f32) -> Vec<f32> {
    let rows = blur_lines(plane, width, height, 1, width, sigma);
    blur_lines(&rows, height, width, width, 1, sigma)
}

fn blur_lines(
    plane: &[f32],
    length: usize,
    lines: usize,
    step: usize,
    line_step: usize,
    sigma: f32,
) -> Vec<f32> {
    let mut out = vec![0.0; plane.len()];
    let mut line = vec![0.0; length];
    for index in 0..lines {
        for (position, value) in line.iter_mut().enumerate() {
            *value = plane[index * line_step + position * step];
        }
        let blurred = if sigma < 4.0 {
            direct(&line, sigma)
        } else {
            (0..3).fold(line.clone(), |current, _| boxed(&current, sigma))
        };
        for (position, value) in blurred.into_iter().enumerate() {
            out[index * line_step + position * step] = value;
        }
    }
    out
}

fn direct(line: &[f32], sigma: f32) -> Vec<f32> {
    if sigma < 0.3 {
        return line.to_vec();
    }
    let radius = (3.0 * sigma).ceil() as isize;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|offset| (-(offset * offset) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let last = line.len() as isize - 1;
    (0..line.len() as isize)
        .map(|centre| {
            weights
                .iter()
                .zip(-radius..=radius)
                .map(|(weight, offset)| weight * line[(centre + offset).clamp(0, last) as usize])
                .sum::<f32>()
                / total
        })
        .collect()
}

fn boxed(line: &[f32], sigma: f32) -> Vec<f32> {
    let width = (4.0 * sigma * sigma + 1.0).sqrt();
    let radius = ((width - 1.0) / 2.0).round().max(1.0) as isize;
    let last = line.len() as isize - 1;
    let at = |position: isize| line[position.clamp(0, last) as usize];
    let span = (2 * radius + 1) as f32;
    let mut running: f32 = (-radius..=radius).map(at).sum();
    let mut out = Vec::with_capacity(line.len());
    for centre in 0..line.len() as isize {
        out.push(running / span);
        running += at(centre + radius + 1) - at(centre - radius);
    }
    out
}

fn lab_of(xyz: [f32; 3], white: [f32; 3]) -> [f32; 3] {
    let f = |t: f32| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let [fx, fy, fz] = [0, 1, 2].map(|channel| f(xyz[channel] / white[channel]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

pub fn delta_e_2000(first: [f32; 3], second: [f32; 3]) -> f32 {
    let [l1, a1, b1] = first.map(f64::from);
    let [l2, a2, b2] = second.map(f64::from);
    let chroma_mean = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
    let seventh = chroma_mean.powi(7);
    let stretch = 1.0 + 0.5 * (1.0 - (seventh / (seventh + 25f64.powi(7))).sqrt());
    let (a1, a2) = (a1 * stretch, a2 * stretch);
    let (c1, c2) = (a1.hypot(b1), a2.hypot(b2));
    let hue = |a: f64, b: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            b.atan2(a).to_degrees().rem_euclid(360.0)
        }
    };
    let (h1, h2) = (hue(a1, b1), hue(a2, b2));
    let hue_step = if c1 * c2 == 0.0 {
        0.0
    } else if (h2 - h1).abs() <= 180.0 {
        h2 - h1
    } else if h2 - h1 > 180.0 {
        h2 - h1 - 360.0
    } else {
        h2 - h1 + 360.0
    };
    let delta_l = l2 - l1;
    let delta_c = c2 - c1;
    let delta_h = 2.0 * (c1 * c2).sqrt() * (hue_step.to_radians() / 2.0).sin();
    let mean_l = (l1 + l2) / 2.0;
    let mean_c = (c1 + c2) / 2.0;
    let mean_h = if c1 * c2 == 0.0 {
        h1 + h2
    } else if (h1 - h2).abs() <= 180.0 {
        (h1 + h2) / 2.0
    } else if h1 + h2 < 360.0 {
        (h1 + h2 + 360.0) / 2.0
    } else {
        (h1 + h2 - 360.0) / 2.0
    };
    let cos = |degrees: f64| degrees.to_radians().cos();
    let t =
        1.0 - 0.17 * cos(mean_h - 30.0) + 0.24 * cos(2.0 * mean_h) + 0.32 * cos(3.0 * mean_h + 6.0)
            - 0.20 * cos(4.0 * mean_h - 63.0);
    let rotation_angle = 30.0 * (-((mean_h - 275.0) / 25.0).powi(2)).exp();
    let mean_c7 = mean_c.powi(7);
    let rotation_chroma = 2.0 * (mean_c7 / (mean_c7 + 25f64.powi(7))).sqrt();
    let lightness_scale =
        1.0 + 0.015 * (mean_l - 50.0).powi(2) / (20.0 + (mean_l - 50.0).powi(2)).sqrt();
    let chroma_scale = 1.0 + 0.045 * mean_c;
    let hue_scale = 1.0 + 0.015 * mean_c * t;
    let rotation = -(2.0 * rotation_angle).to_radians().sin() * rotation_chroma;
    let (dl, dc, dh) = (
        delta_l / lightness_scale,
        delta_c / chroma_scale,
        delta_h / hue_scale,
    );
    (dl * dl + dc * dc + dh * dh + rotation * dc * dh).sqrt() as f32
}

pub fn ssim(first: &[f32], second: &[f32], width: usize, height: usize) -> f32 {
    const WINDOW: f32 = 1.5;
    let (c1, c2) = ((0.01f32 * 100.0).powi(2), (0.03f32 * 100.0).powi(2));
    let product = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| x * y).collect::<Vec<_>>();
    let blur = |plane: &[f32]| gaussian(plane, width, height, WINDOW);
    let (mean1, mean2) = (blur(first), blur(second));
    let (square1, square2) = (blur(&product(first, first)), blur(&product(second, second)));
    let cross = blur(&product(first, second));
    let total: f64 = (0..first.len())
        .map(|i| {
            let (m1, m2) = (mean1[i], mean2[i]);
            let (v1, v2) = (square1[i] - m1 * m1, square2[i] - m2 * m2);
            let covariance = cross[i] - m1 * m2;
            f64::from(
                ((2.0 * m1 * m2 + c1) * (2.0 * covariance + c2))
                    / ((m1 * m1 + m2 * m2 + c1) * (v1 + v2 + c2)),
            )
        })
        .sum();
    (total / first.len() as f64) as f32
}

fn apply(matrix: [[f32; 3]; 3], vector: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
}

fn mul(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..3).map(|k| a[row][k] * b[k][column]).sum())
    })
}

fn inverse(m: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let cofactor = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant: f32 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
    std::array::from_fn(|row| std::array::from_fn(|column| cofactor(column, row) / determinant))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_e_matches_published_pairs() {
        let pairs = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, -1.0, 2.0], [50.0, 0.0, 0.0], 2.3669),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
            (
                [22.7233, 20.0904, -46.694],
                [23.0331, 14.973, -42.5619],
                2.0373,
            ),
        ];
        for (first, second, expected) in pairs {
            let value = delta_e_2000(first, second);
            assert!((value - expected).abs() < 1e-3, "{value} vs {expected}");
        }
    }
}
