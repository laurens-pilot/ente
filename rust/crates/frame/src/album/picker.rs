use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Library, LocalTime, Orientation, Photo};

const MATCHING_WEIGHT: u64 = 3;
const UNKNOWN_WEIGHT: u64 = 2;
const MISMATCHED_WEIGHT: u64 = 1;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picker {
    rng: u64,
    shown: BTreeSet<i64>,
    last: Option<i64>,
}

impl Picker {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: seed,
            ..Self::default()
        }
    }

    pub fn shown_in_cycle(&self) -> usize {
        self.shown.len()
    }

    pub fn next(
        &mut self,
        library: &Library,
        now: &LocalTime,
        orientation: Orientation,
    ) -> Option<i64> {
        self.shown.retain(|&id| library.contains(id));
        if library.photos().all(|photo| self.shown.contains(&photo.id)) {
            self.shown.clear();
            if library.len() > 1
                && let Some(last) = self.last
            {
                self.shown.insert(last);
            }
        }
        let random = self.next_random();
        let unshown = |photo: &&Photo| !self.shown.contains(&photo.id);
        let anniversaries = library
            .photos()
            .filter(unshown)
            .any(|photo| photo.is_on_this_day(now));
        let eligible =
            |photo: &&Photo| unshown(photo) && (!anniversaries || photo.is_on_this_day(now));
        let weight = |photo: &Photo| match photo.orientation() {
            None => UNKNOWN_WEIGHT,
            Some(Orientation::Square) => UNKNOWN_WEIGHT,
            Some(found) if found == orientation => MATCHING_WEIGHT,
            Some(_) => MISMATCHED_WEIGHT,
        };
        let total: u64 = library.photos().filter(eligible).map(weight).sum();
        if total == 0 {
            return None;
        }
        let mut remaining = random % total;
        let chosen = library
            .photos()
            .filter(eligible)
            .find(|photo| {
                let weight = weight(photo);
                if remaining < weight {
                    true
                } else {
                    remaining -= weight;
                    false
                }
            })?
            .id;
        self.shown.insert(chosen);
        self.last = Some(chosen);
        Some(chosen)
    }

    fn next_random(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.rng;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::album::library::tests::{micros, noon, photo};

    fn library(photos: impl IntoIterator<Item = Photo>) -> Library {
        let mut library = Library::default();
        for photo in photos {
            library.upsert(photo);
        }
        library
    }

    #[test]
    fn shows_everything_once_per_cycle() {
        let library = library((1..=20).map(|id| photo(id, micros(2026, 6, 1))));
        let now = noon(2026, 11, 27);
        let mut picker = Picker::new(7);
        let mut seen: Vec<i64> = (0..20)
            .map(|_| picker.next(&library, &now, Orientation::Portrait).unwrap())
            .collect();
        seen.sort_unstable();
        assert_eq!(seen, (1..=20).collect::<Vec<_>>());

        let last = picker.last;
        let first_of_next = picker.next(&library, &now, Orientation::Portrait);
        assert_ne!(first_of_next, last);
        assert_eq!(picker.shown_in_cycle(), 2);
    }

    #[test]
    fn prefers_photos_from_this_day_in_earlier_years() {
        let mut photos: Vec<Photo> = (1..=30).map(|id| photo(id, micros(2025, 5, 1))).collect();
        photos.push(photo(100, micros(2024, 11, 26)));
        photos.push(photo(101, micros(2023, 11, 29)));
        let library = library(photos);
        let now = noon(2026, 11, 27);
        let mut picker = Picker::new(1);
        let mut first_two = [
            picker.next(&library, &now, Orientation::Portrait).unwrap(),
            picker.next(&library, &now, Orientation::Portrait).unwrap(),
        ];
        first_two.sort_unstable();
        assert_eq!(first_two, [100, 101]);
        assert!(picker.next(&library, &now, Orientation::Portrait).unwrap() < 100);
    }

    #[test]
    fn favours_matching_orientation() {
        let photos = (1..=200).map(|id| {
            let mut photo = photo(id, micros(2025, 5, 1));
            let portrait = id % 2 == 0;
            photo.width = Some(if portrait { 3 } else { 4 });
            photo.height = Some(if portrait { 4 } else { 3 });
            photo
        });
        let library = library(photos);
        let now = noon(2026, 11, 27);
        let mut picker = Picker::new(3);
        let portrait_in_first_half = (0..100)
            .filter(|_| picker.next(&library, &now, Orientation::Portrait).unwrap() % 2 == 0)
            .count();
        assert!(portrait_in_first_half > 60, "{portrait_in_first_half}");
    }

    #[test]
    fn handles_empty_and_single_photo_libraries() {
        let now = noon(2026, 11, 27);
        let mut picker = Picker::new(0);
        assert_eq!(
            picker.next(&Library::default(), &now, Orientation::Portrait),
            None
        );
        let single = library([photo(5, 0)]);
        for _ in 0..3 {
            assert_eq!(picker.next(&single, &now, Orientation::Landscape), Some(5));
        }
    }

    #[test]
    fn state_round_trips_and_forgets_removed_photos() {
        let mut library = library((1..=5).map(|id| photo(id, 0)));
        let now = noon(2026, 11, 27);
        let mut picker = Picker::new(11);
        for _ in 0..3 {
            picker.next(&library, &now, Orientation::Portrait);
        }
        let json = serde_json::to_string(&picker).unwrap();
        let mut restored: Picker = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, picker);

        let shown: Vec<i64> = picker.shown.iter().copied().collect();
        library.remove(shown[0]);
        let next = restored
            .next(&library, &now, Orientation::Portrait)
            .unwrap();
        assert!(!shown.contains(&next));
        assert!(!restored.shown.contains(&shown[0]));
    }
}
