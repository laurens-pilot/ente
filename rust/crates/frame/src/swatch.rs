use crate::{
    image::{Generated, ImageError, Rect, render_into},
    panel::{Frame, Ink, PanelProfile},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Swatch {
    pub frame: Frame,
    pub patches: Vec<(Ink, Rect)>,
    pub grey_ramp: Rect,
    pub hue_ramp: Rect,
}

pub fn swatch(profile: &PanelProfile) -> Result<Swatch, ImageError> {
    let (width, height) = (profile.width, profile.height);
    let white = code_of(profile, Ink::White);
    let black = code_of(profile, Ink::Black);
    let mut frame = Frame::new(profile, white);
    let margin = (width.min(height) / 32).max(2);
    let ramp_height = height / 8;
    let columns = if width >= height { 3 } else { 2 }.min(profile.palette().len() as u32);
    let rows = (profile.palette().len() as u32).div_ceil(columns);
    let area_height = height - 4 * margin - 2 * ramp_height;
    let cell_width = (width - 2 * margin) / columns;
    let cell_height = area_height / rows;
    let inset = margin / 2;
    let mut patches = Vec::new();
    for (index, entry) in profile.palette().iter().enumerate() {
        let index = index as u32;
        let rect = Rect {
            x: margin + (index % columns) * cell_width + inset,
            y: margin + (index / columns) * cell_height + inset,
            width: cell_width - 2 * inset,
            height: cell_height - 2 * inset,
        };
        fill(&mut frame, rect, entry.code);
        patches.push((entry.ink, rect));
    }
    let ramp_width = width - 2 * margin;
    let grey_ramp = Rect {
        x: margin,
        y: height - 2 * margin - 2 * ramp_height,
        width: ramp_width,
        height: ramp_height,
    };
    let last = (ramp_width - 1).max(1);
    render_into(
        &mut Generated::new(ramp_width, ramp_height, move |x, _| {
            [(x * 255 / last) as u8; 3]
        }),
        profile,
        &mut frame,
        grey_ramp,
    )?;
    let hue_ramp = Rect {
        y: height - margin - ramp_height,
        ..grey_ramp
    };
    let rows_last = (ramp_height - 1).max(1);
    render_into(
        &mut Generated::new(ramp_width, ramp_height, move |x, y| {
            hue(
                x as f32 / last as f32,
                1.0 - 0.5 * y as f32 / rows_last as f32,
            )
        }),
        profile,
        &mut frame,
        hue_ramp,
    )?;
    for y in 0..margin {
        for x in 0..margin - y {
            frame.set(x, y, black);
        }
        frame.set(width - 1, y, black);
    }
    for y in margin..2 * margin {
        frame.set(0, y, black);
    }
    Ok(Swatch {
        frame,
        patches,
        grey_ramp,
        hue_ramp,
    })
}

fn code_of(profile: &PanelProfile, ink: Ink) -> u8 {
    profile.index_of(ink).map_or(0, |index| profile.code(index))
}

fn fill(frame: &mut Frame, rect: Rect, code: u8) {
    for y in rect.y..rect.y + rect.height {
        for x in rect.x..rect.x + rect.width {
            frame.set(x, y, code);
        }
    }
}

fn hue(position: f32, value: f32) -> [u8; 3] {
    let sector = (position.clamp(0.0, 1.0) * 6.0).min(5.999);
    let fraction = sector.fract();
    let (r, g, b) = match sector as u32 {
        0 => (1.0, fraction, 0.0),
        1 => (1.0 - fraction, 1.0, 0.0),
        2 => (0.0, 1.0, fraction),
        3 => (0.0, 1.0 - fraction, 1.0),
        4 => (fraction, 0.0, 1.0),
        _ => (1.0, 0.0, 1.0 - fraction),
    };
    [r, g, b].map(|channel: f32| (channel * value * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Panel;

    #[test]
    fn every_panel_gets_solid_patches_for_each_ink() {
        for panel in Panel::ALL {
            let profile = panel.profile();
            let swatch = swatch(&profile).unwrap();
            assert_eq!(swatch.patches.len(), profile.palette().len());
            for ((ink, rect), entry) in swatch.patches.iter().zip(profile.palette()) {
                assert_eq!(*ink, entry.ink);
                assert!(rect.width > 0 && rect.height > 0);
                assert!(rect.x + rect.width <= profile.width);
                assert!(rect.y + rect.height <= profile.height);
                for (x, y) in [
                    (rect.x, rect.y),
                    (rect.x + rect.width - 1, rect.y + rect.height - 1),
                ] {
                    assert_eq!(swatch.frame.code(x, y), entry.code, "{panel:?} {ink:?}");
                }
            }
            assert!(swatch.hue_ramp.y + swatch.hue_ramp.height <= profile.height);
        }
    }

    #[test]
    fn marks_the_origin_and_last_column() {
        let profile = Panel::Spectra6In13_3.profile();
        let swatch = swatch(&profile).unwrap();
        assert_eq!(swatch.frame.code(0, 0), 0x0);
        assert_eq!(swatch.frame.code(profile.width - 1, 0), 0x0);
        assert_eq!(swatch.frame.code(profile.width - 2, 0), 0x1);
        assert_eq!(swatch.frame.code(1, 50), 0x1);
        assert_eq!(swatch.frame.code(0, 50), 0x0);
    }

    #[test]
    fn hue_wheel_hits_primaries() {
        assert_eq!(hue(0.0, 1.0), [255, 0, 0]);
        assert_eq!(hue(1.0 / 3.0, 1.0), [0, 255, 0]);
        assert_eq!(hue(2.0 / 3.0, 0.5), [0, 0, 128]);
    }
}
