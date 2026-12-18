//! Timestamp formatting for log records.

use once_cell::sync::OnceCell;
use std::io::Write as _;
use time::{OffsetDateTime, UtcOffset};

static LOCAL_OFFSET: OnceCell<UtcOffset> = OnceCell::new();

fn offset() -> UtcOffset {
    *LOCAL_OFFSET.get_or_init(|| UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC))
}

/// Current local time.
pub(crate) fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc().to_offset(offset())
}

/// Converts a [`std::time::SystemTime`] to local time.
pub(crate) fn local_from_system(system: std::time::SystemTime) -> OffsetDateTime {
    OffsetDateTime::from(system).to_offset(offset())
}

/// Writes `YYYY-MM-DD HH:MM:SS.mmm` to `out`.
pub(crate) fn format_into(out: &mut Vec<u8>, now: OffsetDateTime) {
    let _ = write!(
        out,
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond(),
    );
}

/// Calendar day as `YYYYMMDD`, used for daily rotation.
pub(crate) const fn day(now: OffsetDateTime) -> u32 {
    let year = now.year().cast_unsigned();
    let month = now.month() as u32;
    let day = now.day() as u32;
    year * 10_000 + month * 100 + day
}

/// Timestamp fragment used in rotated file names.
pub(crate) fn rotation_stamp(now: OffsetDateTime) -> String {
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}_{:03}",
        now.year(),
        now.month() as u8,
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond(),
    )
}

#[cfg(test)]
mod tests {
    use super::{day, format_into};
    use time::{Date, Month, Time};

    #[test]
    fn formats_fixed_timestamp() {
        let datetime = Date::from_calendar_date(2026, Month::December, 11)
            .expect("date")
            .with_time(Time::from_hms_milli(9, 8, 7, 65).expect("time"))
            .assume_utc();
        let mut buf = Vec::new();
        format_into(&mut buf, datetime);
        assert_eq!(
            String::from_utf8(buf).expect("utf8"),
            "2026-12-11 09:08:07.065"
        );
        assert_eq!(day(datetime), 20_261_211);
    }
}
