use chrono::{DateTime, NaiveDate};

pub const IST_UTC_OFFSET_MINUTES: i32 = 5 * 60 + 30;

pub const DAILY_SLOT_MINUTES: [i64; 4] = [8 * 60, 12 * 60, 16 * 60, 20 * 60];

const SECONDS_PER_DAY: i64 = 24 * 60 * 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LocalTime {
    pub unix_seconds: i64,
    pub utc_offset_minutes: i32,
}

impl LocalTime {
    pub fn ist(unix_seconds: i64) -> Self {
        Self {
            unix_seconds,
            utc_offset_minutes: IST_UTC_OFFSET_MINUTES,
        }
    }

    pub fn next_slot(&self) -> i64 {
        let local = self.local_seconds();
        let midnight = local.div_euclid(SECONDS_PER_DAY) * SECONDS_PER_DAY;
        let slot = DAILY_SLOT_MINUTES
            .iter()
            .map(|minutes| midnight + minutes * 60)
            .find(|&slot| slot > local)
            .unwrap_or(midnight + SECONDS_PER_DAY + DAILY_SLOT_MINUTES[0] * 60);
        slot - self.offset_seconds()
    }

    pub fn current_slot(&self) -> i64 {
        let local = self.local_seconds();
        let midnight = local.div_euclid(SECONDS_PER_DAY) * SECONDS_PER_DAY;
        let last = DAILY_SLOT_MINUTES[DAILY_SLOT_MINUTES.len() - 1];
        let slot = DAILY_SLOT_MINUTES
            .iter()
            .rev()
            .map(|minutes| midnight + minutes * 60)
            .find(|&slot| slot <= local)
            .unwrap_or(midnight - SECONDS_PER_DAY + last * 60);
        slot - self.offset_seconds()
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
        LocalTime::ist(
            offset
                .with_ymd_and_hms(year, month, day, hour, minute, 0)
                .unwrap()
                .timestamp(),
        )
    }

    #[test]
    fn next_slot_is_strictly_after_now() {
        assert_eq!(
            ist(2026, 11, 27, 7, 59).next_slot(),
            ist(2026, 11, 27, 8, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 8, 0).next_slot(),
            ist(2026, 11, 27, 12, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 13, 30).next_slot(),
            ist(2026, 11, 27, 16, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 20, 0).next_slot(),
            ist(2026, 11, 28, 8, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 12, 31, 23, 59).next_slot(),
            ist(2027, 1, 1, 8, 0).unix_seconds
        );
    }

    #[test]
    fn current_slot_is_at_or_before_now() {
        assert_eq!(
            ist(2026, 11, 27, 8, 0).current_slot(),
            ist(2026, 11, 27, 8, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 19, 59).current_slot(),
            ist(2026, 11, 27, 16, 0).unix_seconds
        );
        assert_eq!(
            ist(2026, 11, 27, 3, 0).current_slot(),
            ist(2026, 11, 26, 20, 0).unix_seconds
        );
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
