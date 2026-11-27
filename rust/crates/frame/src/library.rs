use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use ente_core::crypto::{Header, Key};
use serde::{Deserialize, Serialize};

use crate::{LocalTime, Orientation, Result, schedule::local_date, secret::Secret};

const ON_THIS_DAY_WINDOW_DAYS: i64 = 3;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Image,
    LivePhoto,
    Video,
    Other,
}

impl Kind {
    pub(crate) fn from_file_type(file_type: Option<i64>) -> Self {
        match file_type {
            Some(0) => Self::Image,
            Some(1) => Self::Video,
            Some(2) => Self::LivePhoto,
            _ => Self::Other,
        }
    }

    pub fn is_displayable(self) -> bool {
        matches!(self, Self::Image | Self::LivePhoto)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub id: i64,
    pub kind: Kind,
    pub taken_at_micros: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utc_offset_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    file_key: Secret,
    thumbnail_header: String,
}

impl Photo {
    pub(crate) fn new(
        id: i64,
        kind: Kind,
        taken_at_micros: i64,
        file_key: &Key,
        thumbnail_header: String,
    ) -> Self {
        Self {
            id,
            kind,
            taken_at_micros,
            utc_offset_minutes: None,
            width: None,
            height: None,
            file_key: Secret::from_key(file_key),
            thumbnail_header,
        }
    }

    pub fn orientation(&self) -> Option<Orientation> {
        Some(Orientation::of(self.width?, self.height?))
    }

    pub(crate) fn file_key(&self) -> Result<Key> {
        self.file_key.key()
    }

    pub(crate) fn thumbnail_header(&self) -> Result<Header> {
        Ok(Header::try_from_slice(&ente_core::b64::decode(
            &self.thumbnail_header,
        )?)?)
    }

    pub fn is_on_this_day(&self, now: &LocalTime) -> bool {
        let offset = self.utc_offset_minutes.unwrap_or(now.utc_offset_minutes);
        let taken = local_date(self.taken_at_micros.div_euclid(1_000_000), offset);
        let today = now.date();
        taken.year() < today.year()
            && (today.year() - 1..=today.year() + 1)
                .filter_map(|year| anniversary(taken, year))
                .any(|date| (date - today).num_days().abs() <= ON_THIS_DAY_WINDOW_DAYS)
    }
}

fn anniversary(date: NaiveDate, year: i32) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year, date.month(), date.day())
        .or_else(|| NaiveDate::from_ymd_opt(year, date.month(), date.day() - 1))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub images: usize,
    pub live_photos: usize,
    pub videos: usize,
    pub others: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Library {
    #[serde(rename = "collectionID")]
    collection_id: Option<i64>,
    cursor: i64,
    photos: BTreeMap<i64, Photo>,
    skipped: BTreeMap<i64, Kind>,
}

impl Library {
    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    pub fn collection_id(&self) -> Option<i64> {
        self.collection_id
    }

    pub fn len(&self) -> usize {
        self.photos.len()
    }

    pub fn is_empty(&self) -> bool {
        self.photos.is_empty()
    }

    pub fn photos(&self) -> impl Iterator<Item = &Photo> {
        self.photos.values()
    }

    pub fn photo(&self, id: i64) -> Option<&Photo> {
        self.photos.get(&id)
    }

    pub fn contains(&self, id: i64) -> bool {
        self.photos.contains_key(&id)
    }

    pub fn counts(&self) -> Counts {
        let mut counts = Counts::default();
        for kind in self
            .photos
            .values()
            .map(|photo| photo.kind)
            .chain(self.skipped.values().copied())
        {
            match kind {
                Kind::Image => counts.images += 1,
                Kind::LivePhoto => counts.live_photos += 1,
                Kind::Video => counts.videos += 1,
                Kind::Other => counts.others += 1,
            }
        }
        counts
    }

    pub fn on_this_day(&self, now: &LocalTime) -> impl Iterator<Item = &Photo> {
        self.photos().filter(move |photo| photo.is_on_this_day(now))
    }

    pub fn record_dimensions(&mut self, id: i64, width: u32, height: u32) {
        if let Some(photo) = self.photos.get_mut(&id)
            && (photo.width.is_none() || photo.height.is_none())
        {
            photo.width = Some(width);
            photo.height = Some(height);
        }
    }

    pub(crate) fn reset_for(&mut self, collection_id: i64) {
        if self.collection_id != Some(collection_id) {
            *self = Self {
                collection_id: Some(collection_id),
                ..Self::default()
            };
        }
    }

    pub(crate) fn upsert(&mut self, photo: Photo) {
        self.skipped.remove(&photo.id);
        self.photos.insert(photo.id, photo);
    }

    pub(crate) fn skip(&mut self, id: i64, kind: Kind) {
        self.photos.remove(&id);
        self.skipped.insert(id, kind);
    }

    pub(crate) fn remove(&mut self, id: i64) -> bool {
        self.photos.remove(&id).is_some() | self.skipped.remove(&id).is_some()
    }

    pub(crate) fn set_cursor(&mut self, cursor: i64) {
        self.cursor = cursor;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};

    pub(crate) fn photo(id: i64, taken_at_micros: i64) -> Photo {
        Photo::new(
            id,
            Kind::Image,
            taken_at_micros,
            &Key::generate(),
            ente_core::b64::encode(&[0; 24]),
        )
    }

    pub(crate) fn micros(year: i32, month: u32, day: u32) -> i64 {
        FixedOffset::east_opt(crate::IST_UTC_OFFSET_MINUTES * 60)
            .unwrap()
            .with_ymd_and_hms(year, month, day, 12, 0, 0)
            .unwrap()
            .timestamp()
            * 1_000_000
    }

    pub(crate) fn noon(year: i32, month: u32, day: u32) -> LocalTime {
        LocalTime::ist(micros(year, month, day) / 1_000_000)
    }

    #[test]
    fn on_this_day_covers_three_days_in_earlier_years() {
        let now = noon(2026, 11, 27);
        assert!(photo(1, micros(2025, 11, 27)).is_on_this_day(&now));
        assert!(photo(1, micros(2019, 11, 24)).is_on_this_day(&now));
        assert!(photo(1, micros(2024, 11, 30)).is_on_this_day(&now));
        assert!(!photo(1, micros(2024, 12, 1)).is_on_this_day(&now));
        assert!(!photo(1, micros(2026, 11, 27)).is_on_this_day(&now));
        assert!(!photo(1, micros(2025, 6, 1)).is_on_this_day(&now));
    }

    #[test]
    fn on_this_day_wraps_around_new_year_and_leap_days() {
        assert!(photo(1, micros(2024, 12, 30)).is_on_this_day(&noon(2027, 1, 1)));
        assert!(photo(1, micros(2025, 1, 2)).is_on_this_day(&noon(2026, 12, 31)));
        assert!(photo(1, micros(2024, 2, 29)).is_on_this_day(&noon(2026, 3, 1)));
    }

    #[test]
    fn photo_offset_decides_its_calendar_day() {
        let mut late = photo(1, micros(2025, 11, 23) + 11 * 3_600_000_000);
        assert!(!late.is_on_this_day(&noon(2026, 11, 27)));
        late.utc_offset_minutes = Some(-8 * 60);
        assert!(!late.is_on_this_day(&noon(2026, 11, 27)));
        late.utc_offset_minutes = Some(14 * 60);
        assert!(late.is_on_this_day(&noon(2026, 11, 27)));
    }

    #[test]
    fn counts_include_skipped_media() {
        let mut library = Library::default();
        library.upsert(photo(1, 0));
        library.upsert(Photo {
            kind: Kind::LivePhoto,
            ..photo(2, 0)
        });
        library.skip(3, Kind::Video);
        library.skip(4, Kind::Other);
        assert_eq!(
            library.counts(),
            Counts {
                images: 1,
                live_photos: 1,
                videos: 1,
                others: 1
            }
        );
        assert!(library.remove(3));
        assert!(!library.remove(3));
        assert_eq!(library.counts().videos, 0);
    }

    #[test]
    fn records_dimensions_only_when_unknown() {
        let mut library = Library::default();
        library.upsert(photo(1, 0));
        library.record_dimensions(1, 3, 4);
        library.record_dimensions(1, 4, 3);
        assert_eq!(
            library.photo(1).unwrap().orientation(),
            Some(Orientation::Portrait)
        );
    }

    #[test]
    fn switching_collection_resets_state() {
        let mut library = Library::default();
        library.reset_for(1);
        library.upsert(photo(1, 0));
        library.set_cursor(10);
        library.reset_for(1);
        assert_eq!(library.len(), 1);
        library.reset_for(2);
        assert!(library.is_empty());
        assert_eq!(library.cursor(), 0);
        assert_eq!(library.collection_id(), Some(2));
    }

    #[test]
    fn serialized_state_redacts_nothing_but_debug_does() {
        let mut library = Library::default();
        library.upsert(photo(1, 0));
        let json = serde_json::to_string(&library).unwrap();
        let restored: Library = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, library);
        assert!(format!("{library:?}").contains("<redacted>"));
    }
}
