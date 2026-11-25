use chrono::NaiveDate;
use std::fmt;

use crate::month::parse_task_date;

/// An inclusive calendar date range (`start <= end`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DateRange {
    start: NaiveDate,
    end: NaiveDate,
}

impl DateRange {
    /// Construct an inclusive date range, ordering endpoints chronologically.
    pub fn inclusive(first: NaiveDate, second: NaiveDate) -> Self {
        if first <= second {
            Self {
                start: first,
                end: second,
            }
        } else {
            Self {
                start: second,
                end: first,
            }
        }
    }

    /// Return the inclusive start date.
    pub fn start(self) -> NaiveDate {
        self.start
    }

    /// Return the inclusive end date.
    pub fn end(self) -> NaiveDate {
        self.end
    }

    /// Check whether `date` lies within this range inclusively.
    pub fn contains(self, date: NaiveDate) -> bool {
        self.start <= date && date <= self.end
    }

    /// Check whether a Task `YYYY-MM-DD` date string lies within this range.
    pub fn matches(self, date: &str) -> bool {
        parse_task_date(date).is_some_and(|date| self.contains(date))
    }
}

impl fmt::Display for DateRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} \u{2013} {}", self.start, self.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn inclusive_orders_endpoints_and_formats_with_en_dash() {
        let range = DateRange::inclusive(date(2026, 11, 24), date(2026, 11, 5));
        assert_eq!(range.start(), date(2026, 11, 5));
        assert_eq!(range.end(), date(2026, 11, 24));
        assert_eq!(range.to_string(), "2026-11-05 \u{2013} 2026-11-24");
    }

    #[test]
    fn contains_checks_inclusive_date_bounds() {
        let range = DateRange::inclusive(date(2026, 11, 5), date(2026, 11, 24));
        assert!(!range.contains(date(2026, 11, 4)));
        assert!(range.contains(date(2026, 11, 5)));
        assert!(range.contains(date(2026, 11, 15)));
        assert!(range.contains(date(2026, 11, 24)));
        assert!(!range.contains(date(2026, 11, 25)));
    }
}
