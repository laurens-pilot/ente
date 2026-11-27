#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearRgb(pub [f32; 3]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Oklab {
    pub(crate) l: f32,
    pub(crate) a: f32,
    pub(crate) b: f32,
}

const D50_WHITE: [f32; 3] = [0.964_22, 1.0, 0.825_21];

const XYZ_D50_TO_LINEAR_SRGB: [[f32; 3]; 3] = [
    [3.133_856, -1.616_867, -0.490_615],
    [-0.978_768, 1.916_142, 0.033_454],
    [0.071_945, -0.228_991, 1.405_243],
];

pub(crate) fn lab_to_linear_srgb(lab: Lab) -> LinearRgb {
    let fy = (lab.l + 16.0) / 116.0;
    let fx = fy + lab.a / 500.0;
    let fz = fy - lab.b / 200.0;
    let xyz = [
        D50_WHITE[0] * lab_f_inverse(fx),
        D50_WHITE[1] * lab_f_inverse(fy),
        D50_WHITE[2] * lab_f_inverse(fz),
    ];
    LinearRgb(XYZ_D50_TO_LINEAR_SRGB.map(|row| row[0] * xyz[0] + row[1] * xyz[1] + row[2] * xyz[2]))
}

fn lab_f_inverse(t: f32) -> f32 {
    const DELTA: f32 = 6.0 / 29.0;
    if t > DELTA {
        t * t * t
    } else {
        3.0 * DELTA * DELTA * (t - 4.0 / 29.0)
    }
}

impl LinearRgb {
    pub(crate) fn adapted_to(self, white: LinearRgb) -> LinearRgb {
        LinearRgb([0, 1, 2].map(|channel| self.0[channel] / white.0[channel]))
    }

    pub(crate) fn luminance(self) -> f32 {
        0.2126 * self.0[0] + 0.7152 * self.0[1] + 0.0722 * self.0[2]
    }

    pub(crate) fn to_srgb8(self) -> [u8; 3] {
        self.0.map(linear_to_srgb8)
    }

    pub(crate) fn to_oklab(self) -> Oklab {
        self.to_oklab_with(f32::cbrt)
    }

    pub(crate) fn to_oklab_approx(self, cube_root: &CubeRoot) -> Oklab {
        self.to_oklab_with(|value| cube_root.of(value))
    }

    fn to_oklab_with(self, cbrt: impl Fn(f32) -> f32) -> Oklab {
        let [r, g, b] = self.0;
        let l = cbrt(0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b);
        let m = cbrt(0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b);
        let s = cbrt(0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b);
        Oklab {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }
}

const CUBE_ROOT_STEPS: usize = 64;
const MANTISSA_BITS: u32 = 23;

pub(crate) struct CubeRoot {
    octaves: [[f32; CUBE_ROOT_STEPS + 1]; 3],
}

impl CubeRoot {
    pub(crate) fn new() -> Self {
        Self {
            octaves: std::array::from_fn(|octave| {
                std::array::from_fn(|step| {
                    let mantissa = 1.0 + step as f64 / CUBE_ROOT_STEPS as f64;
                    (mantissa * f64::from(1u32 << octave)).cbrt() as f32
                })
            }),
        }
    }

    pub(crate) fn of(&self, value: f32) -> f32 {
        let magnitude = value.abs();
        if magnitude < f32::MIN_POSITIVE {
            return 0.0;
        }
        let bits = magnitude.to_bits();
        let exponent = (bits >> MANTISSA_BITS) as i32 - 127;
        let mantissa = bits & ((1 << MANTISSA_BITS) - 1);
        let position = mantissa as f32 * (CUBE_ROOT_STEPS as f32 / (1u32 << MANTISSA_BITS) as f32);
        let step = position as usize;
        let row = &self.octaves[exponent.rem_euclid(3) as usize];
        let root = row[step] + (position - step as f32) * (row[step + 1] - row[step]);
        let scale = f32::from_bits(((exponent.div_euclid(3) + 127) as u32) << MANTISSA_BITS);
        (root * scale).copysign(value)
    }
}

impl Oklab {
    pub(crate) fn to_linear_rgb(self) -> LinearRgb {
        let l = self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b;
        let m = self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b;
        let s = self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b;
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        LinearRgb([
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ])
    }

    pub(crate) fn weighted_distance_squared(self, other: Oklab, chroma_weight: f32) -> f32 {
        let (dl, da, db) = (self.l - other.l, self.a - other.a, self.b - other.b);
        dl * dl + chroma_weight * (da * da + db * db)
    }
}

pub(crate) fn srgb8_to_linear(value: u8) -> f32 {
    srgb_to_linear(f32::from(value) / 255.0)
}

pub(crate) fn srgb_to_linear(encoded: f32) -> f32 {
    if encoded <= 0.040_45 {
        encoded / 12.92
    } else {
        ((encoded + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb8(value: f32) -> u8 {
    (linear_to_srgb(value) * 255.0).round() as u8
}

pub(crate) fn linear_to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub(crate) fn srgb_to_linear_table() -> [f32; 256] {
    std::array::from_fn(|value| srgb8_to_linear(value as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32, tolerance: f32) -> bool {
        (a - b).abs() <= tolerance
    }

    #[test]
    fn d50_white_lab_maps_to_srgb_white() {
        let white = lab_to_linear_srgb(Lab {
            l: 100.0,
            a: 0.0,
            b: 0.0,
        });
        for channel in white.0 {
            assert!(close(channel, 1.0, 2e-3), "{white:?}");
        }
    }

    #[test]
    fn lab_mid_grey_has_expected_luminance() {
        let grey = lab_to_linear_srgb(Lab {
            l: 50.0,
            a: 0.0,
            b: 0.0,
        });
        assert!(close(grey.luminance(), 0.184_19, 2e-3), "{grey:?}");
    }

    #[test]
    fn oklab_round_trips_and_has_unit_white() {
        let white = LinearRgb([1.0; 3]).to_oklab();
        assert!(close(white.l, 1.0, 1e-3));
        assert!(close(white.a, 0.0, 1e-3) && close(white.b, 0.0, 1e-3));
        for rgb in [[0.2, 0.5, 0.9], [0.9, 0.1, 0.05], [0.0, 0.0, 0.0]] {
            let back = LinearRgb(rgb).to_oklab().to_linear_rgb();
            for (a, b) in rgb.iter().zip(back.0) {
                assert!(close(*a, b, 1e-4), "{rgb:?} {back:?}");
            }
        }
    }

    #[test]
    fn approximate_cube_root_is_close() {
        let cube_root = CubeRoot::new();
        for step in -2000..=2000 {
            let value = step as f32 / 1000.0;
            let exact = value.cbrt();
            assert!(
                close(cube_root.of(value), exact, 2e-5 + exact.abs() * 2e-5),
                "{value}"
            );
        }
        for value in [1e-30f32, 3e-7, 0.0001, 7.5, 1e12] {
            let ratio = cube_root.of(value) / value.cbrt();
            assert!(close(ratio, 1.0, 2e-5), "{value}");
        }
        assert_eq!(cube_root.of(0.0), 0.0);
    }

    #[test]
    fn srgb_transfer_round_trips() {
        for value in 0..=255u8 {
            assert_eq!(linear_to_srgb8(srgb8_to_linear(value)), value);
        }
    }
}
