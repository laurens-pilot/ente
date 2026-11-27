pub(super) const NATURAL_ORDER: [u8; 64] = natural_order();

const fn natural_order() -> [u8; 64] {
    let mut order = [0u8; 64];
    let mut position = 0;
    let mut diagonal = 0;
    while diagonal < 15 {
        let mut step = 0;
        while step <= diagonal {
            let row = if diagonal % 2 == 0 {
                diagonal - step
            } else {
                step
            };
            let column = diagonal - row;
            if row < 8 && column < 8 {
                order[position] = (row * 8 + column) as u8;
                position += 1;
            }
            step += 1;
        }
        diagonal += 1;
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_every_position_along_alternating_diagonals() {
        assert_eq!(&NATURAL_ORDER[..10], &[0, 1, 8, 16, 9, 2, 3, 10, 17, 24]);
        assert_eq!(&NATURAL_ORDER[58..], &[61, 54, 47, 55, 62, 63]);
        let mut seen = [false; 64];
        for &position in &NATURAL_ORDER {
            seen[usize::from(position)] = true;
        }
        assert!(seen.iter().all(|&visited| visited));
    }
}
