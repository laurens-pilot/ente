use chrono::{DateTime, NaiveDate};

pub const IST_UTC_OFFSET_MINUTES: i32 = 5 * 60 + 30;

const DAILY_SLOT_MINUTES: [i64; 2] = [2 * 60, 14 * 60];

const SLOT_SPREAD_MINUTES: i64 = 60;

const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalTime {
    pub unix_seconds: i64,
    pub utc_offset_minutes: i32,
    pub slot_delay_minutes: i64,
}

impl LocalTime {
    pub fn new(unix_seconds: i64, utc_offset_minutes: i32) -> Self {
        Self {
            unix_seconds,
            utc_offset_minutes,
            slot_delay_minutes: 0,
        }
    }

    pub fn with_slot_delay(self, minutes: i64) -> Self {
        Self {
            slot_delay_minutes: minutes.clamp(0, SLOT_SPREAD_MINUTES - 1),
            ..self
        }
    }

    pub fn next_slot(&self) -> i64 {
        let local = self.local_seconds();
        let slot = self
            .local_slots()
            .find(|&slot| slot > local)
            .unwrap_or(local + SECONDS_PER_DAY);
        slot - self.offset_seconds()
    }

    pub fn current_slot(&self) -> i64 {
        let local = self.local_seconds();
        let slot = self
            .local_slots()
            .take_while(|&slot| slot <= local)
            .last()
            .unwrap_or(local);
        slot - self.offset_seconds()
    }

    fn local_slots(&self) -> impl Iterator<Item = i64> {
        let midnight = self.local_seconds().div_euclid(SECONDS_PER_DAY) * SECONDS_PER_DAY;
        let delay = self.slot_delay_minutes * 60;
        (-1..=1).flat_map(move |day| {
            DAILY_SLOT_MINUTES
                .iter()
                .map(move |minutes| midnight + day * SECONDS_PER_DAY + minutes * 60 + delay)
        })
    }

    pub(crate) fn date(&self) -> NaiveDate {
        local_date(self.unix_seconds, self.utc_offset_minutes)
    }

    fn offset_seconds(&self) -> i64 {
        i64::from(self.utc_offset_minutes) * 60
    }

    fn local_seconds(&self) -> i64 {
        self.unix_seconds + self.offset_seconds()
    }
}

pub fn slot_delay_minutes(device_id: &[u8]) -> i64 {
    let spread = device_id
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    i64::try_from(spread % SLOT_SPREAD_MINUTES.unsigned_abs()).unwrap_or_default()
}

pub(crate) fn local_date(unix_seconds: i64, utc_offset_minutes: i32) -> NaiveDate {
    let local = unix_seconds.saturating_add(i64::from(utc_offset_minutes) * 60);
    DateTime::from_timestamp(local.div_euclid(SECONDS_PER_DAY) * SECONDS_PER_DAY, 0)
        .map(|time| time.date_naive())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};

    fn ist(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> LocalTime {
        let offset = FixedOffset::east_opt(IST_UTC_OFFSET_MINUTES * 60).unwrap();
        LocalTime::new(
            offset
                .with_ymd_and_hms(year, month, day, hour, minute, 0)
                .unwrap()
                .timestamp(),
            IST_UTC_OFFSET_MINUTES,
        )
    }

    #[test]
    fn next_slot_is_strictly_after_now() {
        assert_eq!(
            ist(2026, 11, 27, 1, 59).next_slot(),
            ist(2026, 11, 27, 2, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 2, 0).next_slot(),
            ist(2026, 11, 27, 14, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 14, 0).next_slot(),
            ist(2026, 11, 28, 2, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 12, 31, 23, 59).next_slot(),
            ist(2027, 1, 1, 2, 0).unix_seconds
        );
    }

    #[test]
    fn current_slot_is_at_or_before_now() {
        assert_eq!(
            ist(2026, 11, 27, 2, 0).current_slot(),
            ist(2026, 11, 27, 2, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 13, 59).current_slot(),
            ist(2026, 11, 27, 2, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 1, 0).current_slot(),
            ist(2026, 11, 26, 14, 0).unix_seconds
        );
    }

    #[test]
    fn slots_shift_by_the_frame_delay() {
        let delayed = |time: LocalTime| time.with_slot_delay(37);
        assert_eq!(
            delayed(ist(2026, 11, 27, 2, 30)).next_slot(),
            ist(2026, 11, 27, 2, 37).unix_seconds
        );
        assert_eq!(
            delayed(ist(2026, 11, 27, 2, 30)).current_slot(),
            ist(2026, 11, 26, 14, 37).unix_seconds
        );
        assert_eq!(
            delayed(ist(2026, 11, 27, 23, 0)).next_slot(),
            ist(2026, 11, 28, 2, 37).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 2, 30)
                .with_slot_delay(500)
                .slot_delay_minutes,
            SLOT_SPREAD_MINUTES - 1
        );
    }

    #[test]
    fn delays_are_stable_and_spread_across_the_hour() {
        let first = slot_delay_minutes(&[0xe0, 0x72, 0xa1, 0xfa, 0x48, 0x80]);
        assert_eq!(
            first,
            slot_delay_minutes(&[0xe0, 0x72, 0xa1, 0xfa, 0x48, 0x80])
        );
        let delays: std::collections::BTreeSet<i64> = (0u8..=255)
            .map(|last| slot_delay_minutes(&[0xe0, 0x72, 0xa1, 0xfa, 0x48, last]))
            .collect();
        assert!(
            delays
                .iter()
                .all(|delay| (0..SLOT_SPREAD_MINUTES).contains(delay))
        );
        assert!(delays.len() > 40);
    }

    #[test]
    fn local_date_uses_the_offset() {
        let time = ist(2026, 11, 28, 1, 0);
        assert_eq!(time.date(), NaiveDate::from_ymd_opt(2026, 11, 28).unwrap());
        assert_eq!(
            local_date(time.unix_seconds, 0),
            NaiveDate::from_ymd_opt(2026, 11, 27).unwrap()
        );
    }
}
