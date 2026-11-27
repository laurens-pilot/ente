use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};
use serde::{Deserialize, Serialize};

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
const TITLE_SIZE: f32 = 0.08;
const TITLE_LINE_SPACING: f32 = 1.25;
const MAX_TITLE_LINES: usize = 3;
const MAX_BODY_LINES: usize = 5;
const TITLE_GAP: f32 = 0.06;
const MAX_ALBUM_CHARS: usize = 32;
const ELLIPSIS: char = '\u{2026}';

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Status {
    WifiDown { network: String },
    Unreachable,
    EmptyAlbum { album: Option<String> },
    Unpaired,
}

impl Status {
    fn wording(&self, font: &FontRef<'_>) -> (String, String) {
        match self {
            Self::WifiDown { network } => (
                "Can\u{2019}t connect to Wi-Fi".to_owned(),
                match printable(font, network) {
                    Some(network) => format!(
                        "The frame can\u{2019}t join \u{201c}{network}\u{201d}. Check that the network is on and in range. The frame keeps trying."
                    ),
                    None => "Check that the network is on and in range. The frame keeps trying."
                        .to_owned(),
                },
            ),
            Self::Unreachable => (
                "Can\u{2019}t reach Ente".to_owned(),
                "The frame is online, but Ente isn\u{2019}t answering. The frame keeps trying."
                    .to_owned(),
            ),
            Self::EmptyAlbum { album } => (
                match album.as_deref().and_then(|album| printable(font, album)) {
                    Some(album) => format!("No photos in \u{201c}{album}\u{201d} yet"),
                    None => "No photos in this album yet".to_owned(),
                },
                "Photos you add to the album in Ente Photos will appear here.".to_owned(),
            ),
            Self::Unpaired => (
                "This frame was unpaired".to_owned(),
                "A new pairing code will appear in a moment.".to_owned(),
            ),
        }
    }
}

pub fn pairing_screen(profile: &PanelProfile, code: &str) -> Result<Frame> {
    let (display, text) = fonts()?;
    let mut canvas = Canvas::blank(profile);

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

    canvas.draw_brand(&text);
    Ok(canvas.frame)
}

pub fn status_screen(profile: &PanelProfile, status: &Status) -> Result<Frame> {
    let (display, text) = fonts()?;
    let mut canvas = Canvas::blank(profile);
    let (width, height) = (profile.width as f32, profile.height as f32);
    let unit = width.min(height);
    let available = width - 2.0 * unit * MARGIN;
    let (title, body) = status.wording(&display);

    let (title_size, title_lines) = wrapped(
        &display,
        (unit * TITLE_SIZE).max(MIN_TEXT_PX),
        &title,
        available,
        MAX_TITLE_LINES,
    );
    let (body_size, body_lines) = wrapped(
        &text,
        (unit * BODY_SIZE).max(MIN_TEXT_PX),
        &body,
        available,
        MAX_BODY_LINES,
    );
    let title_advance = title_size * TITLE_LINE_SPACING;
    let body_advance = body_size * LINE_SPACING;
    let title_cap = cap_height(&display) * title_size;
    let body_cap = cap_height(&text) * body_size;
    let gap = unit * TITLE_GAP;
    let title_height = title_advance * title_lines.len().saturating_sub(1) as f32 + title_cap;
    let body_height = body_advance * body_lines.len().saturating_sub(1) as f32 + body_cap;
    let top = height * BLOCK_CENTRE - (title_height + gap + body_height) / 2.0;

    for (index, line) in title_lines.iter().enumerate() {
        let line = Line::new(&display, title_size, line, 0.0);
        canvas.draw(&line, width, top + title_cap + title_advance * index as f32);
    }
    let first_body_baseline = top + title_height + gap + body_cap;
    for (index, line) in body_lines.iter().enumerate() {
        let line = Line::new(&text, body_size, line, 0.0);
        canvas.draw(
            &line,
            width,
            first_body_baseline + body_advance * index as f32,
        );
    }
    canvas.draw_brand(&text);
    Ok(canvas.frame)
}

fn fonts() -> Result<(FontRef<'static>, FontRef<'static>)> {
    Ok((
        FontRef::try_from_slice(DISPLAY_FONT).map_err(|_| Error::InvalidFont)?,
        FontRef::try_from_slice(TEXT_FONT).map_err(|_| Error::InvalidFont)?,
    ))
}

fn printable(font: &FontRef<'_>, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty()
        || name
            .chars()
            .any(|character| font.glyph_id(character).0 == 0)
    {
        return None;
    }
    if name.chars().count() <= MAX_ALBUM_CHARS {
        return Some(name.to_owned());
    }
    let shortened: String = name.chars().take(MAX_ALBUM_CHARS - 1).collect();
    Some(format!("{}{ELLIPSIS}", shortened.trim_end()))
}

fn wrapped(
    font: &FontRef<'_>,
    size: f32,
    text: &str,
    available: f32,
    max_lines: usize,
) -> (f32, Vec<String>) {
    let mut size = size;
    for _ in 0..MAX_SHRINKS {
        let lines = word_wrap(font, size, text, available);
        let fits = lines.len() <= max_lines
            && lines
                .iter()
                .all(|line| Line::new(font, size, line, 0.0).width <= available);
        if fits {
            return (size, lines);
        }
        size *= SHRINK_STEP;
    }
    (size, word_wrap(font, size, text, available))
}

fn word_wrap(font: &FontRef<'_>, size: f32, text: &str, available: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if current.is_empty() || Line::new(font, size, &candidate, 0.0).width <= available {
            current = candidate;
        } else {
            lines.push(std::mem::replace(&mut current, word.to_owned()));
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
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
    fn blank(profile: &PanelProfile) -> Self {
        Self {
            frame: Frame::new(profile, ink_code(profile, Ink::White)),
            ink: ink_code(profile, Ink::Black),
        }
    }

    fn draw_brand(&mut self, font: &FontRef<'_>) {
        let (width, height) = (self.frame.width as f32, self.frame.height as f32);
        let unit = width.min(height);
        let brand = Line::new(font, (unit * BRAND_SIZE).max(MIN_TEXT_PX), BRAND, 0.0);
        self.draw(&brand, width, height - unit * MARGIN);
    }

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

    fn statuses() -> Vec<Status> {
        vec![
            Status::WifiDown {
                network: "Ente Office 5G".to_owned(),
            },
            Status::WifiDown {
                network: "\u{1f4f6}".to_owned(),
            },
            Status::Unreachable,
            Status::EmptyAlbum {
                album: Some("Hackathon".to_owned()),
            },
            Status::EmptyAlbum {
                album: Some(
                    "A really quite long album name about our trip to the mountains".to_owned(),
                ),
            },
            Status::EmptyAlbum { album: None },
            Status::Unpaired,
        ]
    }

    #[test]
    fn status_screens_are_black_on_white_inside_the_margins() {
        for profile in profiles() {
            let white = ink_code(&profile, Ink::White);
            let black = ink_code(&profile, Ink::Black);
            let margin = (profile.width.min(profile.height) as f32 * MARGIN / 2.0) as u32;
            let mut frames = Vec::new();
            for status in statuses() {
                let frame = status_screen(&profile, &status).unwrap();
                assert_eq!(frame.bytes.len(), profile.frame_bytes());
                let pixels = inked(&frame, black);
                assert!(!pixels.is_empty(), "{status:?}");
                for &(x, y) in &pixels {
                    assert!(
                        x >= margin
                            && x < frame.width - margin
                            && y >= margin
                            && y < frame.height - margin,
                        "{status:?} {profile:?} {x},{y}"
                    );
                }
                for y in 0..frame.height {
                    for x in 0..frame.width {
                        let code = frame.code(x, y);
                        assert!(code == white || code == black);
                    }
                }
                frames.push(frame.bytes);
            }
            for (index, frame) in frames.iter().enumerate() {
                assert!(!frames[index + 1..].contains(frame), "{index}");
            }
        }
    }

    #[test]
    fn album_and_network_names_fall_back_when_they_cannot_be_drawn() {
        let display = FontRef::try_from_slice(DISPLAY_FONT).unwrap();
        assert_eq!(printable(&display, " Office "), Some("Office".to_owned()));
        assert_eq!(printable(&display, "\u{1f4f7} trip"), None);
        assert_eq!(printable(&display, "   "), None);
        let long = printable(&display, &"x".repeat(100)).unwrap();
        assert_eq!(long.chars().count(), MAX_ALBUM_CHARS);
        assert!(long.ends_with(ELLIPSIS));
        let (title, _) = Status::EmptyAlbum {
            album: Some("\u{4e2d}\u{6587}".to_owned()),
        }
        .wording(&display);
        assert_eq!(title, "No photos in this album yet");
    }

    #[test]
    fn words_wrap_within_the_available_width() {
        let text = FontRef::try_from_slice(TEXT_FONT).unwrap();
        let lines = word_wrap(&text, 20.0, "one two three four five six seven", 120.0);
        assert!(lines.len() > 1);
        assert_eq!(lines.join(" "), "one two three four five six seven");
        for line in &lines {
            assert!(Line::new(&text, 20.0, line, 0.0).width <= 120.0, "{line}");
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
