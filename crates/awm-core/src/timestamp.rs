use chrono::{DateTime, NaiveDateTime};

pub(crate) fn normalize_timestamp(value: &str) -> Option<String> {
    if DateTime::parse_from_rfc3339(value).is_ok() {
        return Some(value.to_owned());
    }
    let local = value.replace(' ', "T");
    NaiveDateTime::parse_from_str(&local, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .map(|_| local)
}
