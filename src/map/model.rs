// The map's rules: what shows on a day (`shows`), places' pins, the
// bounds.
use time::Date;

use crate::todos::TodoAtPlace;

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
// that's past), overdue also on today, or undated (always); never before
// it `starts`.
fn shows(due: Option<Date>, starts: Option<Date>, day: Date, today: Date) -> Option<When> {
    if starts.is_some_and(|starts| starts > day) {
        return None;
    }
    match due {
        None => Some(When::Any),
        Some(due) if due == day && due < today => Some(When::Overdue),
        Some(due) if due == day => Some(When::Due),
        Some(due) if day == today && due < today => Some(When::Overdue),
        Some(_) => None,
    }
}

// `south,west,north,east` around every pin, any day, so the view stays put
// from day to day; None with no pins.
pub(super) fn bounds(stops: &[TodoAtPlace]) -> Option<String> {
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
    id: i64,
    pub(super) name: &'a str,
    pub(super) lat: f64,
    pub(super) lon: f64,
    pub(super) when: When,
    pub(super) todos: Vec<(&'a TodoAtPlace, When)>,
}

// The day's pins; `stops` come grouped by place.
pub(super) fn pins(stops: &[TodoAtPlace], day: Date, today: Date) -> Vec<Pin<'_>> {
    let mut pins: Vec<Pin> = Vec::new();
    for stop in stops {
        let Some(when) = shows(stop.due, stop.starts, day, today) else {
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
        assert_eq!(shows(None, None, today, today), Some(When::Any));
        assert_eq!(shows(None, None, tomorrow, today), Some(When::Any));
        assert_eq!(
            shows(parse("2026-12-28"), None, today, today),
            Some(When::Due)
        );
        assert_eq!(shows(parse("2026-12-29"), None, today, today), None);
        assert_eq!(
            shows(parse("2026-12-29"), None, tomorrow, today),
            Some(When::Due)
        );
        // Overdue: on today only.
        assert_eq!(
            shows(parse("2026-12-20"), None, today, today),
            Some(When::Overdue)
        );
        assert_eq!(shows(parse("2026-12-20"), None, tomorrow, today), None);
        // On its own day, past: overdue too.
        let past = parse("2026-12-20").ok_or("date")?;
        assert_eq!(
            shows(parse("2026-12-20"), None, past, today),
            Some(When::Overdue)
        );
        // Not before its start: undated from tomorrow, then any day after.
        assert_eq!(shows(None, Some(tomorrow), today, today), None);
        assert_eq!(
            shows(None, Some(tomorrow), tomorrow, today),
            Some(When::Any)
        );
        Ok(())
    }
}
