use chrono::{DateTime, FixedOffset, NaiveDateTime};

pub(crate) enum Timestamp {
    Zoned(DateTime<FixedOffset>),
    Local(NaiveDateTime),
}

impl Timestamp {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        if let Ok(value) = DateTime::parse_from_rfc3339(value) {
            return Some(Self::Zoned(value));
        }
        NaiveDateTime::parse_from_str(&value.replace(' ', "T"), "%Y-%m-%dT%H:%M:%S%.f")
            .ok()
            .map(Self::Local)
    }

    pub(crate) fn is_later_than(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Zoned(left), Self::Zoned(right)) => left > right,
            (Self::Local(left), Self::Local(right)) => left > right,
            _ => false,
        }
    }
}
