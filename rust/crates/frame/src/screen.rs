use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};

use crate::{
    Error, Result,
    panel::{Frame, Ink, PanelProfile},
};

const DISPLAY_FONT: &[u8] =
    include_bytes!("../../../../mobile/packages/ente_components/fonts/Inter-Bold.ttf");
const TEXT_FONT: &[u8] =
    include_bytes!("../../../../mobile/packages/ente_components/fonts/Inter-SemiBold.ttf");

const STEPS: [&str; 4] = [
    "Open Ente Photos",
    "open an album",
    "Cast album",
    "Pair using code",
];
const STEP_SEPARATOR: &str = " \u{2192} ";
const BRAND: &str = "Ente Frame";

const MARGIN: f32 = 0.08;
const CODE_TRACKING: f32 = 0.12;
const CODE_MAX_HEIGHT: f32 = 0.2;
const BODY_SIZE: f32 = 0.04;
const BRAND_SIZE: f32 = 0.028;
const MIN_TEXT_PX: f32 = 16.0;
const LINE_SPACING: f32 = 1.4;
const CODE_GAP: f32 = 0.09;
const BLOCK_CENTRE: f32 = 0.46;
const COVERAGE_THRESHOLD: f32 = 0.5;
const SHRINK_STEP: f32 = 0.9;
const MAX_SHRINKS: usize = 12;

pub fn pairing_screen(profile: &PanelProfile, code: &str) -> Result<Frame> {
    let display = FontRef::try_from_slice(DISPLAY_FONT).map_err(|_| Error::InvalidFont)?;
    let text = FontRef::try_from_slice(TEXT_FONT).map_err(|_| Error::InvalidFont)?;
    let white = ink_code(profile, Ink::White);
    let black = ink_code(profile, Ink::Black);
    let mut canvas = Canvas {
        frame: Frame::new(profile, white),
        ink: black,
    };

    let (width, height) = (profile.width as f32, profile.height as f32);
    let unit = width.min(height);
    let available = width - 2.0 * unit * MARGIN;

    let code_size = fitting_size(&display, code, CODE_TRACKING, available)
        .min(height * CODE_MAX_HEIGHT / cap_height(&display));
    let code_line = Line::new(&display, code_size, code, CODE_TRACKING);

    let (body_size, steps) = wrapped_steps(&text, (unit * BODY_SIZE).max(MIN_TEXT_PX), available);
    let body_lines: Vec<Line<'_>> = steps
        .iter()
        .map(|step| Line::new(&text, body_size, step, 0.0))
        .collect();
    let body_advance = body_size * LINE_SPACING;

    let code_height = cap_height(&display) * code_size;
    let gap = unit * CODE_GAP;
    let body_height =
        body_advance * body_lines.len().saturating_sub(1) as f32 + cap_height(&text) * body_size;
    let top = height * BLOCK_CENTRE - (code_height + gap + body_height) / 2.0;

    canvas.draw(&code_line, width, top + code_height);
    let first_body_baseline = top + code_height + gap + cap_height(&text) * body_size;
    for (index, line) in body_lines.iter().enumerate() {
        canvas.draw(
            line,
            width,
            first_body_baseline + body_advance * index as f32,
        );
    }

    let brand_size = (unit * BRAND_SIZE).max(MIN_TEXT_PX);
    let brand = Line::new(&text, brand_size, BRAND, 0.0);
    canvas.draw(&brand, width, height - unit * MARGIN);

    Ok(canvas.frame)
}

fn ink_code(profile: &PanelProfile, ink: Ink) -> u8 {
    profile.index_of(ink).map_or(0, |index| profile.code(index))
}

fn cap_height(font: &FontRef<'_>) -> f32 {
    let id = font.glyph_id('H');
    let height = font
        .outline(id)
        .map(|outline| (outline.bounds.max.y - outline.bounds.min.y).abs())
        .unwrap_or_else(|| font.ascent_unscaled());
    height / font.height_unscaled()
}

fn fitting_size(font: &FontRef<'_>, text: &str, tracking: f32, available: f32) -> f32 {
    let probe = 100.0;
    probe * available / Line::new(font, probe, text, tracking).width
}

fn wrapped_steps(font: &FontRef<'_>, size: f32, available: f32) -> (f32, Vec<String>) {
    let mut size = size;
    for _ in 0..MAX_SHRINKS {
        if let Some(lines) = balanced_lines(font, size, available) {
            return (size, lines);
        }
        size *= SHRINK_STEP;
    }
    (size, STEPS.iter().map(|step| (*step).to_owned()).collect())
}

fn balanced_lines(font: &FontRef<'_>, size: f32, available: f32) -> Option<Vec<String>> {
    let breaks = STEPS.len() - 1;
    (0..1u32 << breaks)
        .map(lines_for)
        .filter_map(|lines| {
            let widest = lines
                .iter()
                .map(|line| Line::new(font, size, line, 0.0).width)
                .fold(0.0, f32::max);
            (widest <= available).then_some((lines, widest))
        })
        .min_by(|(first, first_widest), (second, second_widest)| {
            first
                .len()
                .cmp(&second.len())
                .then(first_widest.total_cmp(second_widest))
        })
        .map(|(lines, _)| lines)
}

fn lines_for(break_mask: u32) -> Vec<String> {
    let continuation = STEP_SEPARATOR.trim_end();
    let mut lines = Vec::new();
    let mut current = String::from(STEPS[0]);
    for (index, step) in STEPS.iter().enumerate().skip(1) {
        if break_mask & (1 << (index - 1)) != 0 {
            lines.push(format!("{current}{continuation}"));
            current = (*step).to_owned();
        } else {
            current = format!("{current}{STEP_SEPARATOR}{step}");
        }
    }
    lines.push(current);
    lines
}

struct Line<'a> {
    font: &'a FontRef<'a>,
    scale: PxScale,
    glyphs: Vec<(GlyphId, f32)>,
    width: f32,
}

impl<'a> Line<'a> {
    fn new(font: &'a FontRef<'a>, size: f32, text: &str, tracking: f32) -> Self {
        let scale = PxScale::from(size);
        let scaled = font.as_scaled(scale);
        let mut glyphs = Vec::with_capacity(text.len());
        let mut caret = 0.0;
        let mut previous: Option<GlyphId> = None;
        for character in text.chars() {
            let id = scaled.glyph_id(character);
            if let Some(previous) = previous {
                caret += scaled.kern(previous, id) + tracking * size;
            }
            glyphs.push((id, caret));
            caret += scaled.h_advance(id);
            previous = Some(id);
        }
        Self {
            font,
            scale,
            glyphs,
            width: caret,
        }
    }
}

struct Canvas {
    frame: Frame,
    ink: u8,
}

impl Canvas {
    fn draw(&mut self, line: &Line<'_>, canvas_width: f32, baseline: f32) {
        let left = ((canvas_width - line.width) / 2.0).round();
        let baseline = baseline.round();
        for &(id, offset) in &line.glyphs {
            let glyph = id.with_scale_and_position(line.scale, point(left + offset, baseline));
            let Some(outlined) = line.font.outline_glyph(glyph) else {
                continue;
            };
            let bounds = outlined.px_bounds();
            outlined.draw(|x, y, coverage| {
                if coverage >= COVERAGE_THRESHOLD {
                    self.plot(
                        bounds.min.x as i64 + i64::from(x),
                        bounds.min.y as i64 + i64::from(y),
                    );
                }
            });
        }
    }

    fn plot(&mut self, x: i64, y: i64) {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return;
        };
        if x < self.frame.width && y < self.frame.height {
            self.frame.set(x, y, self.ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::{Panel, Rotation};

    fn profiles() -> Vec<PanelProfile> {
        let mut profiles: Vec<PanelProfile> =
            Panel::ALL.iter().map(|panel| panel.profile()).collect();
        profiles.push(Panel::Spectra6In13_3.profile().rotated(Rotation::Clockwise));
        profiles.push(
            Panel::Spectra6In7_3
                .profile()
                .rotated(Rotation::CounterClockwise),
        );
        profiles
    }

    fn inked(frame: &Frame, black: u8) -> Vec<(u32, u32)> {
        (0..frame.height)
            .flat_map(|y| (0..frame.width).map(move |x| (x, y)))
            .filter(|&(x, y)| frame.code(x, y) == black)
            .collect()
    }

    #[test]
    fn fonts_have_every_glyph_the_screen_uses() {
        let display = FontRef::try_from_slice(DISPLAY_FONT).unwrap();
        let text = FontRef::try_from_slice(TEXT_FONT).unwrap();
        for character in "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".chars() {
            assert_ne!(display.glyph_id(character).0, 0, "{character}");
        }
        for character in STEPS
            .concat()
            .chars()
            .chain(STEP_SEPARATOR.chars())
            .chain(BRAND.chars())
        {
            assert_ne!(text.glyph_id(character).0, 0, "{character}");
        }
    }

    #[test]
    fn draws_only_black_on_white_inside_the_margins() {
        for profile in profiles() {
            let white = ink_code(&profile, Ink::White);
            let black = ink_code(&profile, Ink::Black);
            let frame = pairing_screen(&profile, "AB12CD").unwrap();
            assert_eq!(frame.bytes.len(), profile.frame_bytes());
            assert_eq!((frame.width, frame.height), (profile.width, profile.height));
            let mut black_pixels = 0;
            for y in 0..frame.height {
                for x in 0..frame.width {
                    let code = frame.code(x, y);
                    assert!(code == white || code == black, "{profile:?}");
                    black_pixels += usize::from(code == black);
                }
            }
            assert!(black_pixels > 0, "{:?}", profile.rotation);
            let margin = (profile.width.min(profile.height) as f32 * MARGIN / 2.0) as u32;
            for x in 0..frame.width {
                for y in (0..margin).chain(frame.height - margin..frame.height) {
                    assert_eq!(frame.code(x, y), white, "{x},{y}");
                }
            }
        }
    }

    fn tallest_band(rows: &[u32]) -> (u32, u32) {
        let mut bands: Vec<(u32, u32)> = Vec::new();
        for &row in rows {
            match bands.last_mut() {
                Some((_, end)) if row <= *end + 1 => *end = row,
                _ => bands.push((row, row)),
            }
        }
        bands
            .into_iter()
            .max_by_key(|&(start, end)| end - start)
            .unwrap()
    }

    #[test]
    fn code_is_large_and_centred() {
        for profile in [
            Panel::Spectra6In13_3.profile(),
            Panel::Spectra6In13_3.profile().rotated(Rotation::Clockwise),
            Panel::Spectra6In7_3.profile(),
        ] {
            let black = ink_code(&profile, Ink::Black);
            let frame = pairing_screen(&profile, "XQ7K2M").unwrap();
            let pixels = inked(&frame, black);
            let mut rows: Vec<u32> = pixels.iter().map(|&(_, y)| y).collect();
            rows.dedup();
            let (top, bottom) = tallest_band(&rows);
            let code: Vec<u32> = pixels
                .iter()
                .filter(|&&(_, y)| (top..=bottom).contains(&y))
                .map(|&(x, _)| x)
                .collect();
            let left = *code.iter().min().unwrap();
            let right = *code.iter().max().unwrap();
            let slack = left.abs_diff(profile.width - 1 - right);
            assert!(slack <= profile.width / 50, "{slack}");
            assert!(right - left > profile.width * 2 / 3, "{}", right - left);
            assert!(bottom - top > profile.height / 14, "{}", bottom - top);
        }
    }

    #[test]
    fn different_codes_draw_different_screens() {
        let profile = Panel::Spectra6In7_3.profile();
        let first = pairing_screen(&profile, "AAAAAA").unwrap();
        let second = pairing_screen(&profile, "BBBBBB").unwrap();
        assert_ne!(first.bytes, second.bytes);
    }

    #[test]
    fn steps_wrap_into_balanced_lines_at_separators() {
        let text = FontRef::try_from_slice(TEXT_FONT).unwrap();
        assert_eq!(
            balanced_lines(&text, 20.0, 10_000.0).unwrap(),
            vec![STEPS.join(STEP_SEPARATOR)]
        );
        let narrow = balanced_lines(&text, 48.0, 1000.0).unwrap();
        assert_eq!(
            narrow,
            vec![
                format!("{}{STEP_SEPARATOR}{} \u{2192}", STEPS[0], STEPS[1]),
                format!("{}{STEP_SEPARATOR}{}", STEPS[2], STEPS[3]),
            ]
        );
        assert!(balanced_lines(&text, 48.0, 10.0).is_none());
    }
}
