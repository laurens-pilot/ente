use crate::display::color::{LinearRgb, Oklab};

const CONTRAST: f32 = 0.12;
const SATURATION: f32 = 1.2;
const HIGHLIGHT_ROLLOFF: f32 = 0.9;
const TINT_CHROMA: f32 = 0.06;
const SHADOW_CLIP: f32 = 0.08;
const HIGHLIGHT_CLIP: f32 = 0.97;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ToneMap {
    black: [f32; 3],
}

impl ToneMap {
    pub(crate) fn new(palette: &[LinearRgb]) -> Self {
        let black = palette
            .iter()
            .min_by(|a, b| a.luminance().total_cmp(&b.luminance()))
            .map_or([0.0; 3], |color| color.0);
        Self { black }
    }

    pub(crate) fn apply(&self, pixel: &mut [f32]) {
        let lab = LinearRgb([pixel[0], pixel[1], pixel[2]]).to_oklab();
        let lightness = ((lab.l - SHADOW_CLIP) / (HIGHLIGHT_CLIP - SHADOW_CLIP)).clamp(0.0, 1.0);
        let lightness = lightness + CONTRAST * (smoothstep(lightness) - lightness);
        let chroma = SATURATION * highlight_chroma(lightness, lab.a.hypot(lab.b));
        let styled = Oklab {
            l: lightness,
            a: lab.a * chroma,
            b: lab.b * chroma,
        }
        .to_linear_rgb();
        for ((value, styled), black) in pixel.iter_mut().zip(styled.0).zip(self.black) {
            *value = black + (1.0 - black) * styled.clamp(0.0, 1.0);
        }
    }
}

fn highlight_chroma(lightness: f32, chroma: f32) -> f32 {
    if lightness <= HIGHLIGHT_ROLLOFF {
        return 1.0;
    }
    let fade = smoothstep(((lightness - HIGHLIGHT_ROLLOFF) / (1.0 - HIGHLIGHT_ROLLOFF)).min(1.0));
    let tint = 1.0 - smoothstep((chroma / TINT_CHROMA).min(1.0));
    1.0 - fade * tint
}

fn smoothstep(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Panel;

    fn tone() -> ToneMap {
        ToneMap::new(Panel::Spectra6In13_3.profile().adapted_palette())
    }

    #[test]
    fn maps_source_range_onto_panel_range() {
        let tone = tone();
        let mut black = [0.0; 3];
        tone.apply(&mut black);
        for (value, expected) in black.iter().zip(tone.black) {
            assert!((value - expected).abs() < 1e-5, "{black:?}");
        }
        let mut white = [1.0; 3];
        tone.apply(&mut white);
        for value in white {
            assert!((value - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn preserves_order_of_greys() {
        let tone = tone();
        let mut previous = 0.0;
        for step in 0..=20 {
            let value = step as f32 / 20.0;
            let mut pixel = [value; 3];
            tone.apply(&mut pixel);
            let luminance = LinearRgb(pixel).luminance();
            assert!(luminance >= previous);
            previous = luminance;
        }
    }

    #[test]
    fn paper_white_and_deep_shadow_snap_to_the_inks() {
        let tone = tone();
        let mut paper = [0.95; 3];
        tone.apply(&mut paper);
        assert!(
            paper.iter().all(|&value| (value - 1.0).abs() < 1e-4),
            "{paper:?}"
        );
        let mut shadow = [0.0003; 3];
        tone.apply(&mut shadow);
        for (value, expected) in shadow.iter().zip(tone.black) {
            assert!((value - expected).abs() < 1e-4);
        }
    }

    #[test]
    fn near_white_loses_its_tint() {
        let tone = tone();
        let mut pixel = [1.0, 0.97, 0.9];
        tone.apply(&mut pixel);
        let lab = LinearRgb(pixel).to_oklab();
        assert!(lab.a.hypot(lab.b) < 0.01, "{lab:?}");
    }

    #[test]
    fn lifts_chroma() {
        let tone = tone();
        let mut pixel = [0.4, 0.2, 0.1];
        let before = LinearRgb([0, 1, 2].map(|c| tone.black[c] + (1.0 - tone.black[c]) * pixel[c]))
            .to_oklab();
        tone.apply(&mut pixel);
        let after = LinearRgb(pixel).to_oklab();
        assert!(after.a.hypot(after.b) > before.a.hypot(before.b));
    }
}
