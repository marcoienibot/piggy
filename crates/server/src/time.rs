//! Unix time, and dates as the services write them.

use std::time::{SystemTime, UNIX_EPOCH};

const DAY: i64 = 24 * 60 * 60;

/// In seconds.
pub fn unix_now() -> i64 {
    since_epoch().as_secs() as i64
}

/// In milliseconds, like `Date.now()` in a browser.
pub fn unix_now_ms() -> i64 {
    since_epoch().as_millis() as i64
}

fn since_epoch() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is set to after 1970")
}

/// Writes Unix seconds like `2026-03-10T15:00:00.000Z`, which is what JavaScript writes too.
pub fn to_iso(seconds: i64) -> String {
    to_iso_ms(seconds * 1000)
}

pub fn to_iso_ms(milliseconds: i64) -> String {
    let (seconds, rest) = (milliseconds.div_euclid(1000), milliseconds.rem_euclid(1000));
    let (year, month, day) = date(seconds.div_euclid(DAY));
    let time = seconds.rem_euclid(DAY);
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{rest:03}Z")
}

/// Reads a date such as `2026-03-10T15:00:00.000Z` or `2026-03-10T16:00:00+01:00`. The services send
/// UTC, so a date without a time zone is one too.
pub fn from_iso(text: &str) -> Option<i64> {
    let (date, time) = text.split_once('T')?;
    let numbers = |text: &str, separator| -> Option<Vec<i64>> {
        let parts = text.split(separator);
        parts.map(|part| part.parse().ok()).collect()
    };
    let [year, month, day] = numbers(date, '-')?[..] else {
        return None;
    };
    let zone = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (time, zone) = time.split_at(zone);
    let time = time.split('.').next()?;
    let (hour, minute, second) = match numbers(time, ':')?[..] {
        [hour, minute] => (hour, minute, 0),
        [hour, minute, second] => (hour, minute, second),
        _ => return None,
    };
    let offset = match zone.split_at_checked(1) {
        Some((sign @ ("+" | "-"), offset)) => {
            let [hours, minutes] = numbers(offset, ':')?[..] else {
                return None;
            };
            let offset = hours * 3600 + minutes * 60;
            if sign == "+" { offset } else { -offset }
        }
        _ => 0,
    };
    let is_real = (1..=12).contains(&month) && (1..=31).contains(&day);
    is_real.then(|| days(year, month, day) * DAY + hour * 3600 + minute * 60 + second - offset)
}

/// Days since 1970. A year starts in March here, so that the leap day is its last day.
/// <https://howardhinnant.github.io/date_algorithms.html>
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The other way around: year, month and day.
fn date(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_read_and_written() {
        for (seconds, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_399, "2000-02-28T23:59:59.000Z"),
            (951_868_799, "2000-02-29T23:59:59.000Z"),
            (1_773_154_800, "2026-03-10T15:00:00.000Z"),
            (1_798_761_599, "2026-12-31T23:59:59.000Z"),
            (4_107_542_400, "2100-03-01T00:00:00.000Z"),
        ] {
            assert_eq!(to_iso(seconds), text);
            let later = to_iso_ms(seconds * 1000 + 42);
            assert_eq!(later, text.replace(".000Z", ".042Z"));
            assert_eq!(from_iso(text), Some(seconds));
        }
        for text in [
            "2026-03-10T15:00:00Z",
            "2026-03-10T15:00:00",
            "2026-03-10T15:00",
            "2026-03-10T15:00:00.123456Z",
            "2026-03-10T16:30:00+01:30",
            "2026-03-10T07:00:00.000-08:00",
        ] {
            assert_eq!(from_iso(text), Some(1_773_154_800), "{text}");
        }
        for text in [
            "",
            "now",
            "2026-03-10",
            "2026-13-10T15:00:00Z",
            "2026-03-10T15",
        ] {
            assert_eq!(from_iso(text), None, "{text}");
        }
    }

    #[test]
    fn every_day_has_a_date() {
        for day in -200_000..200_000 {
            let (year, month, day_of_month) = date(day);
            assert_eq!(days(year, month, day_of_month), day);
        }
    }
}
