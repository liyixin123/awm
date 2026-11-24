use chrono::{Datelike, NaiveDate};
use std::{error::Error, fmt, str::FromStr};

/// A calendar month parsed from a `YYYY-MM` string.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Month(NaiveDate);

impl Month {
    /// Return the calendar month containing `date`.
    pub fn from_date(date: NaiveDate) -> Self {
        Self(
            NaiveDate::from_ymd_opt(date.year(), date.month(), 1)
                .expect("first day of any NaiveDate month is valid"),
        )
    }

    /// Return the first calendar day of this month.
    pub fn first_day(self) -> NaiveDate {
        self.0
    }

    /// Return the given 1-based day of this month, or `None` if out of range.
    pub fn day(self, day: u32) -> Option<NaiveDate> {
        self.0.with_day(day)
    }

    /// Return the preceding calendar month.
    pub fn prev(self) -> Self {
        let (year, month) = if self.0.month() == 1 {
            (self.0.year() - 1, 12)
        } else {
            (self.0.year(), self.0.month() - 1)
        };
        Self(NaiveDate::from_ymd_opt(year, month, 1).expect("previous calendar month is valid"))
    }

    /// Return the following calendar month.
    pub fn next(self) -> Self {
        let (year, month) = if self.0.month() == 12 {
            (self.0.year() + 1, 1)
        } else {
            (self.0.year(), self.0.month() + 1)
        };
        Self(NaiveDate::from_ymd_opt(year, month, 1).expect("next calendar month is valid"))
    }

    /// Return the number of calendar days in this month.
    pub fn days_in_month(self) -> u32 {
        if self.0.month() == 12 {
            31
        } else {
            NaiveDate::from_ymd_opt(self.0.year(), self.0.month() + 1, 1)
                .expect("next calendar month is valid")
                .pred_opt()
                .expect("last day of month exists")
                .day()
        }
    }

    /// Check whether a Task date falls within this month.
    pub fn matches(self, date: &str) -> bool {
        parse_task_date(date)
            .is_some_and(|date| date.year() == self.0.year() && date.month() == self.0.month())
    }
}

/// Parse a strict `YYYY-MM-DD` task date into a `NaiveDate`.
pub(crate) fn parse_task_date(date: &str) -> Option<NaiveDate> {
    let bytes = date.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes[..4]
            .iter()
            .chain(&bytes[5..7])
            .chain(&bytes[8..])
            .all(u8::is_ascii_digit)
    {
        return None;
    }
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}

impl FromStr for Month {
    type Err = InvalidMonth;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let bytes = value.as_bytes();
        if bytes.len() != 7
            || bytes[4] != b'-'
            || !bytes[..4].iter().chain(&bytes[5..]).all(u8::is_ascii_digit)
        {
            return Err(InvalidMonth);
        }
        NaiveDate::parse_from_str(&format!("{value}-01"), "%Y-%m-%d")
            .map(Self)
            .map_err(|_| InvalidMonth)
    }
}

impl fmt::Display for Month {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0.format("%Y-%m"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidMonth;

impl fmt::Display for InvalidMonth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("expected YYYY-MM with a month from 01 to 12")
    }
}

impl Error for InvalidMonth {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_navigation_crosses_year_boundaries_and_orders_chronologically() {
        let dec_2025: Month = "2025-12".parse().unwrap();
        let jan_2026: Month = "2026-01".parse().unwrap();

        assert_eq!(dec_2025.next(), jan_2026);
        assert_eq!(jan_2026.prev(), dec_2025);
        assert!(dec_2025 < jan_2026);
        assert_eq!(
            Month::from_date(NaiveDate::from_ymd_opt(2026, 1, 19).unwrap()),
            jan_2026
        );
        assert_eq!(
            jan_2026.first_day(),
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
        );
        assert_eq!(jan_2026.day(31), NaiveDate::from_ymd_opt(2026, 1, 31));
        assert_eq!(jan_2026.day(32), None);
        assert_eq!(jan_2026.day(0), None);
    }

    #[test]
    fn days_in_month_handles_leap_years_and_century_rules() {
        for (month, expected) in [
            ("2024-02", 29),
            ("2026-02", 28),
            ("2000-02", 29),
            ("1900-02", 28),
            ("2026-04", 30),
            ("2026-12", 31),
        ] {
            let parsed: Month = month.parse().unwrap();
            assert_eq!(parsed.days_in_month(), expected, "{month}");
        }
    }

    #[test]
    fn month_matches_validates_strict_date_format() {
        let feb: Month = "2026-02".parse().unwrap();
        assert!(feb.matches("2026-02-28"));
        assert!(!feb.matches("+2026-02-01"));
        assert!(!feb.matches("2026-02-29"));
        assert!(!feb.matches("2026-2-01"));
    }
}
