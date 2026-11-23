use chrono::{Datelike, NaiveDate};
use std::{error::Error, fmt, str::FromStr};

/// A calendar month parsed from a `YYYY-MM` string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Month(NaiveDate);

impl Month {
    /// Check whether a Task date falls within this month.
    pub fn matches(self, date: &str) -> bool {
        date.len() == 10
            && NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .is_ok_and(|date| date.year() == self.0.year() && date.month() == self.0.month())
    }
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
