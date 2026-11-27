use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};

use crate::picture::Picture;

const TEXT_FONT: &[u8] =
    include_bytes!("../../../../../mobile/packages/ente_components/fonts/Inter-SemiBold.ttf");

const SKIN: [[u8; 3]; 6] = [
    [243, 205, 180],
    [226, 178, 145],
    [205, 145, 110],
    [170, 112, 80],
    [125, 82, 58],
    [88, 58, 42],
];

const GREYS: [u8; 4] = [64, 110, 150, 200];

pub fn chart(width: usize, height: usize) -> Picture {
    let mut picture = Picture::blank(width, height, 255);
    let band = height / 10;
    grey_ramp(&mut picture, 0, band);
    hue_ramp(&mut picture, band, band, 1.0);
    hue_ramp(&mut picture, 2 * band, band, 0.45);
    patches(&mut picture, 3 * band, band, &SKIN);
    patches(&mut picture, 4 * band, band, &GREYS.map(|grey| [grey; 3]));
    sky(&mut picture, 5 * band, 2 * band);
    text(&mut picture, 7 * band, 3 * band);
    picture
}

fn grey_ramp(picture: &mut Picture, top: usize, rows: usize) {
    let last = (picture.width - 1).max(1);
    for y in top..top + rows {
        for x in 0..picture.width {
            picture.put(x, y, [(x * 255 / last) as u8; 3]);
        }
    }
}

fn hue_ramp(picture: &mut Picture, top: usize, rows: usize, saturation: f32) {
    let last = (picture.width - 1).max(1) as f32;
    for y in top..top + rows {
        let shade = 1.0 - 0.6 * (y - top) as f32 / rows as f32;
        for x in 0..picture.width {
            let [r, g, b] = hue(x as f32 / last);
            let mix = |channel: f32| {
                let value = shade * (1.0 - saturation + saturation * channel);
                (value * 255.0).round() as u8
            };
            picture.put(x, y, [mix(r), mix(g), mix(b)]);
        }
    }
}

fn hue(position: f32) -> [f32; 3] {
    let sector = (position * 6.0).min(5.999);
    let rising = sector.fract();
    match sector as u32 {
        0 => [1.0, rising, 0.0],
        1 => [1.0 - rising, 1.0, 0.0],
        2 => [0.0, 1.0, rising],
        3 => [0.0, 1.0 - rising, 1.0],
        4 => [rising, 0.0, 1.0],
        _ => [1.0, 0.0, 1.0 - rising],
    }
}

fn patches(picture: &mut Picture, top: usize, rows: usize, colours: &[[u8; 3]]) {
    let width = picture.width / colours.len();
    for (index, &colour) in colours.iter().enumerate() {
        for y in top..top + rows {
            for x in index * width..((index + 1) * width).min(picture.width) {
                picture.put(x, y, colour);
            }
        }
    }
}

fn sky(picture: &mut Picture, top: usize, rows: usize) {
    for y in top..top + rows {
        let depth = (y - top) as f32 / rows as f32;
        for x in 0..picture.width {
            let across = x as f32 / picture.width as f32;
            let r = 70.0 + 150.0 * depth + 20.0 * across;
            let g = 130.0 + 100.0 * depth;
            let b = 210.0 + 40.0 * depth - 30.0 * across;
            picture.put(x, y, [r, g, b].map(|value| value.clamp(0.0, 255.0) as u8));
        }
    }
}

fn text(picture: &mut Picture, top: usize, rows: usize) {
    let Ok(font) = FontRef::try_from_slice(TEXT_FONT) else {
        return;
    };
    let half = picture.width / 2;
    for y in top..top + rows {
        for x in half..picture.width {
            picture.put(x, y, [30, 30, 40]);
        }
    }
    let sizes = [9.0, 12.0, 16.0, 24.0, 36.0];
    let mut baseline = top as f32;
    for size in sizes {
        baseline += size * 1.6;
        if baseline as usize >= top + rows {
            break;
        }
        write(picture, &font, size, 8.0, baseline, [20, 20, 20]);
        write(
            picture,
            &font,
            size,
            half as f32 + 8.0,
            baseline,
            [240, 240, 235],
        );
    }
}

fn write(
    picture: &mut Picture,
    font: &FontRef<'_>,
    size: f32,
    left: f32,
    baseline: f32,
    ink: [u8; 3],
) {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut caret = left;
    for character in "Ente frame 0123456789 quick brown fox".chars() {
        let glyph = scaled
            .glyph_id(character)
            .with_scale_and_position(size, point(caret, baseline));
        caret += scaled.h_advance(glyph.id);
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|x, y, coverage| {
            let (px, py) = (
                bounds.min.x as i64 + x as i64,
                bounds.min.y as i64 + y as i64,
            );
            if px < 0 || py < 0 || px as usize >= picture.width || py as usize >= picture.height {
                return;
            }
            let (px, py) = (px as usize, py as usize);
            let under = picture.pixel(px, py);
            let blended = [0, 1, 2].map(|c| {
                (f32::from(under[c]) + coverage * (f32::from(ink[c]) - f32::from(under[c]))).round()
                    as u8
            });
            picture.put(px, py, blended);
        });
    }
}
