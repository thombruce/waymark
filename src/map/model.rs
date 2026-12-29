// The map's rules: what shows on a day (`shows`), places' pins, the
// slider's span, the bounds.
use time::Date;

use super::store::Stop;
use crate::dates;

// When a todo shows, as the list and the pins mark it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum When {
    // No date: every day.
    Any,
    Due,
    Overdue,
}

impl When {
    pub(super) const fn attr(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::Due => "due",
            Self::Overdue => "overdue",
        }
    }
}

// Whether a todo due `due` shows on `day`, and how: on its day (overdue if
// that's past), overdue also on today, or undated (always).
fn shows(due: Option<&str>, day: Date, today: Date) -> Option<When> {
    match due.and_then(dates::parse) {
        None => Some(When::Any),
        Some(due) if due == day && due < today => Some(When::Overdue),
        Some(due) if due == day => Some(When::Due),
        Some(due) if day == today && due < today => Some(When::Overdue),
        Some(_) => None,
    }
}

// The days the slider spans: from today (or the day shown, if earlier) to
// the last due date (or the day shown, if later), and the day's place in it.
pub(super) struct Span {
    pub(super) from: Date,
    pub(super) last: i32,
    pub(super) offset: i32,
}

pub(super) fn span(stops: &[Stop], day: Date, today: Date) -> Span {
    let from = day.min(today);
    let latest = stops
        .iter()
        .filter_map(|stop| stop.due.as_deref().and_then(dates::parse))
        .fold(day.max(today), Date::max);
    let days = |date: Date| {
        date.to_julian_day()
            .checked_sub(from.to_julian_day())
            .unwrap_or(0)
    };
    Span {
        from,
        last: days(latest),
        offset: days(day),
    }
}

// `south,west,north,east` around every pin, any day, so the view stays put
// while scrubbing; None with no pins.
pub(super) fn bounds(stops: &[Stop]) -> Option<String> {
    let first = stops.first()?;
    let (s, w, n, e) = stops.iter().fold(
        (first.lat, first.lon, first.lat, first.lon),
        |(s, w, n, e), stop| {
            (
                s.min(stop.lat),
                w.min(stop.lon),
                n.max(stop.lat),
                e.max(stop.lon),
            )
        },
    );
    Some(format!("{s},{w},{n},{e}"))
}

// A place on a day: where, its todos showing, and how urgent the most
// urgent is (overdue, due, any time), which colours its pin.
pub(super) struct Pin<'a> {
    pub(super) id: i64,
    pub(super) name: &'a str,
    pub(super) lat: f64,
    pub(super) lon: f64,
    pub(super) when: When,
    pub(super) todos: Vec<(&'a Stop, When)>,
}

// The day's pins; `stops` come grouped by place.
pub(super) fn pins(stops: &[Stop], day: Date, today: Date) -> Vec<Pin<'_>> {
    let mut pins: Vec<Pin> = Vec::new();
    for stop in stops {
        let Some(when) = shows(stop.due.as_deref(), day, today) else {
            continue;
        };
        match pins.last_mut() {
            Some(pin) if pin.id == stop.place_id => {
                pin.when = pin.when.max(when);
                pin.todos.push((stop, when));
            }
            _ => pins.push(Pin {
                id: stop.place_id,
                name: &stop.place,
                lat: stop.lat,
                lon: stop.lon,
                when,
                todos: vec![(stop, when)],
            }),
        }
    }
    pins
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{When, shows};
    use crate::dates::parse;

    #[test]
    fn a_day_shows_its_todos_overdue_ones_today_and_undated_always() -> Result<(), &'static str> {
        let today = parse("2026-12-28").ok_or("date")?;
        let tomorrow = parse("2026-12-29").ok_or("date")?;
        assert_eq!(shows(None, today, today), Some(When::Any));
        assert_eq!(shows(None, tomorrow, today), Some(When::Any));
        assert_eq!(shows(Some("2026-12-28"), today, today), Some(When::Due));
        assert_eq!(shows(Some("2026-12-29"), today, today), None);
        assert_eq!(shows(Some("2026-12-29"), tomorrow, today), Some(When::Due));
        // Overdue: on today only.
        assert_eq!(shows(Some("2026-12-20"), today, today), Some(When::Overdue));
        assert_eq!(shows(Some("2026-12-20"), tomorrow, today), None);
        // On its own day, past: overdue too.
        let past = parse("2026-12-20").ok_or("date")?;
        assert_eq!(shows(Some("2026-12-20"), past, today), Some(When::Overdue));
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_lists_places_with_their_open_todos()
    -> Result<(), Box<dyn std::error::Error>> {
        let pool = crate::connect("sqlite::memory:").await?;
        sqlx::query(
            "INSERT INTO places (name, lat, lon) VALUES ('Tesco', 54.3, -2.7), ('Nowhere', NULL, NULL)",
        )
        .execute(&pool)
        .await?;
        crate::todos::insert(&pool, "Milk", None).await?;
        crate::todos::insert(&pool, "Bread", None).await?;
        crate::todos::insert(&pool, "Lost", None).await?;
        sqlx::query("UPDATE todos SET place_id = CASE id WHEN 3 THEN 2 ELSE 1 END")
            .execute(&pool)
            .await?;
        sqlx::query("UPDATE todos SET done = 1 WHERE id = 2")
            .execute(&pool)
            .await?;
        let text = crate::map::ssh::text(pool).await?;
        let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            [
                "Map",
                "Open todos at places on the map.",
                "",
                "Tesco",
                "  #1 ☐ Milk · any time"
            ]
        );
        Ok(())
    }
}
