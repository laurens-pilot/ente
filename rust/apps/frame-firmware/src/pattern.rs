use crate::panel::Color;

pub fn test_pattern(width: usize, height: usize) -> Vec<u8> {
    let mut frame = vec![0; width * height / 2];
    for (y, row) in frame.chunks_exact_mut(width / 2).enumerate() {
        for (pair, byte) in row.iter_mut().enumerate() {
            let left = color_at(width, height, pair * 2, y);
            let right = color_at(width, height, pair * 2 + 1, y);
            *byte = (left.code() << 4) | right.code();
        }
    }
    frame
}

fn color_at(width: usize, height: usize, x: usize, y: usize) -> Color {
    if y < height * 3 / 4 {
        return Color::ALL[x * Color::ALL.len() / width];
    }
    let (cell, first, second) = match x * 3 / width {
        0 => (1, Color::Black, Color::White),
        1 => (2, Color::Black, Color::White),
        _ => (1, Color::Red, Color::Blue),
    };
    if (x / cell + y / cell).is_multiple_of(2) {
        first
    } else {
        second
    }
}
