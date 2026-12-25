//! Archive dates. A 10.x viewer writes UTC with a trailing `Z`; a 9.x viewer
//! writes the same instant without it. Both are read here.

use jiff::{Timestamp, civil::DateTime, tz::TimeZone};

/// Parses a date as the viewer or a caller writes it. A value with no zone is
/// UTC, which is how the archive stores dates.
pub fn parse(raw: &str) -> Result<Timestamp, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("empty date".into());
    }
    raw.parse::<Timestamp>()
        .or_else(|_| {
            raw.parse::<DateTime>()
                .and_then(|date| date.to_zoned_datetime(TimeZone::UTC))
                .map(|date| date.timestamp())
        })
        .map_err(|_| {
            format!("unrecognised date {raw:?}: expected ISO 8601, e.g. 2026-06-10T18:04:17Z")
        })
}

/// Writes an instant the way every viewer version reads a cursor: ISO 8601
/// with no zone, meaning UTC. The fraction is kept, so a cursor never steps
/// back onto messages the caller has already seen.
pub fn format(instant: Timestamp) -> String {
    TimeZone::UTC.to_datetime(instant).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_viewer_shape_and_keeps_its_precision() {
        for (raw, want) in [
            ("2026-06-10T18:04:17", "2026-06-10T18:04:17"),
            ("2026-06-10T18:04:17Z", "2026-06-10T18:04:17"),
            ("2026-06-10T18:04:17.123456Z", "2026-06-10T18:04:17.123456"),
            ("2026-06-10T18:04:17.5", "2026-06-10T18:04:17.5"),
            ("2026-06-10 18:04:17", "2026-06-10T18:04:17"),
            ("2026-06-10T20:04:17+02:00", "2026-06-10T18:04:17"),
        ] {
            assert_eq!(format(parse(raw).unwrap()), want, "{raw}");
        }
    }

    #[test]
    fn refuses_anything_else() {
        for raw in ["", "10/06/2026", "yesterday"] {
            assert!(parse(raw).is_err(), "{raw:?}");
        }
    }
}
