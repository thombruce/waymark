// Due dates: parsed from the date input's ISO form, and shown short.
use time::{Date, Month, OffsetDateTime};

// An ISO date (`2026-12-30`, what `<input type="date">` sends), if it's a
// real one.
pub fn parse(iso: &str) -> Option<Date> {
    let mut parts = iso.split('-');
    // From year 1: HTML's date strings have no year 0.
    let year = parts.next()?.parse().ok().filter(|year: &i32| *year >= 1)?;
    let month = Month::try_from(parts.next()?.parse::<u8>().ok()?).ok()?;
    let day = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Date::from_calendar_date(year, month, day).ok()
}

// ponytail: today in UTC, so near midnight a todo can turn overdue a few
// hours early or late for the visitor; a timezone per account when there
// are accounts.
pub fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

// "30 Dec", with the year only when it isn't this year's.
pub fn label(date: Date, today: Date) -> String {
    let month: String = date.month().to_string().chars().take(3).collect();
    if date.year() == today.year() {
        format!("{} {month}", date.day())
    } else {
        format!("{} {month} {}", date.day(), date.year())
    }
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{label, parse};

    #[test]
    fn only_real_iso_dates_parse() {
        assert!(parse("2028-02-29").is_some(), "a leap day");
        // Stored as written back: always padded, so text order is date order.
        assert_eq!(
            parse("2026-1-5").map(|d| d.to_string()).as_deref(),
            Some("2026-01-05")
        );
        for bad in [
            "0000-01-01",
            "2027-02-29",
            "2026-13-01",
            "2026-12-32",
            "30/12/2026",
            "2026-12",
            "",
            "2026-12-30-1",
        ] {
            assert!(parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn labels_are_short_with_the_year_only_when_needed() -> Result<(), &'static str> {
        let today = parse("2026-12-28").ok_or("today")?;
        assert_eq!(label(parse("2026-12-30").ok_or("date")?, today), "30 Dec");
        assert_eq!(
            label(parse("2027-01-04").ok_or("date")?, today),
            "4 Jan 2027"
        );
        Ok(())
    }
}
