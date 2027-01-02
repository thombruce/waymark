// An event: when it is (and next is, if it repeats), and its form.
use serde::Deserialize;
use time::{Date, Duration};

use crate::dates;
use crate::todos::Refusal;
use crate::todos::repeat::{self, Repeat};

pub(super) struct Event {
    pub(super) id: i64,
    pub(super) title: String,
    pub(super) starts: Date,
    pub(super) ends: Option<Date>,
    pub(super) repeat_every: Option<i32>,
    pub(super) repeat_unit: Option<String>,
    pub(super) repeat_on: Option<String>,
    pub(super) place_id: Option<i64>,
    pub(super) place: Option<String>,
    // What it brings in or costs (`money`): minor units, signed, in the
    // account's currency; each occurrence has it.
    pub(super) amount: Option<i64>,
    pub(super) currency: String,
}

impl Event {
    // Its amount said ("+£2,400.00"), if it has one.
    pub(super) fn money(&self) -> Option<String> {
        self.amount
            .map(|amount| crate::money::format(amount, &self.currency))
    }

    // Its rule: every N units, counted from its start.
    pub(super) fn repeat(&self) -> Option<Repeat> {
        Repeat::from_columns(
            self.repeat_every.map(i64::from),
            self.repeat_unit.as_deref(),
            // Occurrences come round whether or not anything was done.
            Some(repeat::From::Skip.column()),
            self.repeat_on.as_deref(),
        )
    }

    // How many days past its first it lasts (0 for a single day).
    fn length(&self) -> Duration {
        let days = self.ends.and_then(|ends| {
            ends.to_julian_day()
                .checked_sub(self.starts.to_julian_day())
        });
        Duration::days(i64::from(days.unwrap_or(0)))
    }

    // The start of its next occurrence still going on or to come, as of
    // `today` (one under way counts); None if it's over and doesn't repeat.
    pub(super) fn next(&self, today: Date) -> Option<Date> {
        let length = self.length();
        if self
            .starts
            .checked_add(length)
            .is_some_and(|end| end >= today)
        {
            return Some(self.starts);
        }
        let rule = self.repeat()?;
        // The first slot ending today or later: starting after the day
        // before `today - length`.
        let after = today.checked_sub(length)?.previous_day()?;
        rule.next(Some(self.starts), self.starts.day(), after)
    }

    // The days it's on from `first` to `last` (inclusive): each
    // occurrence's, a span's every day, worked out from its rule (never
    // copied), each with the start of its occurrence. Occurrences don't
    // overlap (`check`); a row that skipped it still lists a day once.
    pub(super) fn days(&self, first: Date, last: Date) -> Vec<(Date, Date)> {
        let length = self.length();
        let mut days = Vec::new();
        let mut start = self.next(first);
        while let Some(occurrence) = start.filter(|start| *start <= last) {
            let mut day = Some(occurrence.max(first));
            let end = occurrence
                .checked_add(length)
                .unwrap_or(occurrence)
                .min(last);
            while let Some(date) = day.filter(|date| *date <= end) {
                days.push((date, occurrence));
                day = date.next_day();
            }
            start = self
                .repeat()
                .and_then(|rule| rule.next(Some(occurrence), self.starts.day(), occurrence));
        }
        days.dedup_by_key(|(date, _)| *date);
        days
    }

    // When, short: "25 Dec", or "3 Feb – 8 Feb" for a span, from `start`
    // (an occurrence's).
    pub(super) fn when(&self, start: Date, today: Date) -> String {
        let length = self.length();
        if length == Duration::ZERO {
            return dates::label(start, today);
        }
        let end = start.checked_add(length).unwrap_or(start);
        format!(
            "{} – {}",
            dates::label(start, today),
            dates::label(end, today)
        )
    }
}

// The form as submitted.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub(super) title: String,
    pub(super) starts: String,
    pub(super) ends: String,
    // "" for not repeating.
    pub(super) repeat_unit: String,
    pub(super) repeat_every: String,
    // "last" for the month's last day.
    pub(super) repeat_on: String,
    // "" for nowhere, else a place's id.
    pub(super) place: String,
    // Positive ("2400", empty for none), and which way: `income`, an
    // event's default, or `cost`.
    pub(super) amount: String,
    pub(super) direction: String,
}

impl Draft {
    pub(super) fn of(event: &Event) -> Self {
        Self {
            title: event.title.clone(),
            starts: event.starts.to_string(),
            ends: event.ends.map(|ends| ends.to_string()).unwrap_or_default(),
            repeat_unit: event.repeat_unit.clone().unwrap_or_default(),
            repeat_on: event.repeat_on.clone().unwrap_or_default(),
            repeat_every: event
                .repeat_every
                .map_or_else(|| "1".to_owned(), |every| every.to_string()),
            place: event.place_id.map(|id| id.to_string()).unwrap_or_default(),
            amount: event
                .amount
                .map(|amount| crate::money::field(amount, &event.currency))
                .unwrap_or_default(),
            direction: event
                .amount
                .map_or(crate::money::Direction::Income, crate::money::Direction::of)
                .key()
                .to_owned(),
        }
    }
}

// What a draft saves.
pub(super) struct Checked {
    pub(super) title: String,
    pub(super) starts: Date,
    pub(super) ends: Option<Date>,
    pub(super) repeat: Option<(i32, &'static str)>,
    // "last" (months and years from a month's last day), or none.
    pub(super) repeat_on: Option<&'static str>,
    pub(super) place: Option<i64>,
    pub(super) amount: Option<i64>,
}

// The draft checked: a title, a start, an end not before it, a rule from
// the list, one of `places` (the account's own) or none, and an amount in
// `currency` (income unless marked a cost) or none.
pub(super) fn check(draft: &Draft, places: &[i64], currency: &str) -> Result<Checked, Refusal> {
    let refuse = |field, message| Err(Refusal { field, message });
    let title = match crate::todos::clean(&draft.title) {
        Ok(title) => title,
        Err(crate::todos::TextProblem::Empty) => return refuse("title", "Add a title."),
        Err(crate::todos::TextProblem::Control) => {
            return refuse("title", "Leave out special characters.");
        }
        Err(crate::todos::TextProblem::TooLong) => {
            return refuse("title", "Keep the title to 200 characters.");
        }
    };
    let Some(starts) = dates::parse(draft.starts.trim()) else {
        return refuse("starts", "Give it a date.");
    };
    let ends = match draft.ends.trim() {
        "" => None,
        ends => match dates::parse(ends) {
            Some(ends) if ends >= starts => Some(ends).filter(|ends| *ends > starts),
            Some(_) => return refuse("ends", "End it on or after its start."),
            None => return refuse("ends", "Give a real date, or none."),
        },
    };
    let repeat = match draft.repeat_unit.trim() {
        "" => None,
        unit => {
            let Some(unit) = repeat::Unit::parse(unit) else {
                return refuse("repeat_unit", "Pick how often from the list.");
            };
            let Some(every) = draft
                .repeat_every
                .trim()
                .parse::<i32>()
                .ok()
                .filter(|every| (1..=999).contains(every))
            else {
                return refuse("repeat_every", "Repeat every 1 to 999.");
            };
            // A span repeating must end before it comes round again, at its
            // shortest gap (a ten-day trip weekly, or a 31-day one monthly,
            // would overlap itself). ponytail: months as 28 days, years as
            // 365, a little stricter than the calendar for every 2+ months.
            let gap = i64::from(every).saturating_mul(match unit {
                repeat::Unit::Day => 1,
                repeat::Unit::Week => 7,
                repeat::Unit::Month => 28,
                repeat::Unit::Year => 365,
            });
            let length = ends.map_or(0, |ends| {
                i64::from(ends.to_julian_day().saturating_sub(starts.to_julian_day()))
            });
            if length >= gap {
                return refuse("ends", "End it before it comes round again.");
            }
            Some((every, unit))
        }
    };
    // The month's last day: months and years, from a month's last day.
    let repeat_on = match (draft.repeat_on.trim() == "last", repeat) {
        // Unticked, or "Doesn't repeat" (which ignores it, as it does how
        // many).
        (false, _) | (true, None) => None,
        (true, Some((_, unit))) if unit.counts_months() => {
            if starts.day() != starts.month().length(starts.year()) {
                return refuse("repeat_on", "Start it on a month's last day first.");
            }
            Some("last")
        }
        (true, Some(_)) => {
            return refuse(
                "repeat_on",
                "Only months and years keep to a month's last day.",
            );
        }
    };
    let repeat = repeat.map(|(every, unit)| (every, unit.column()));
    let place = match draft.place.trim() {
        "" => None,
        place => match place.parse::<i64>().ok().filter(|id| places.contains(id)) {
            Some(id) => Some(id),
            None => return refuse("place", "Pick a place from the list."),
        },
    };
    let amount = crate::money::check(
        &draft.amount,
        &draft.direction,
        crate::money::Direction::Income,
        currency,
    )?;
    Ok(Checked {
        title,
        starts,
        ends,
        repeat,
        repeat_on,
        place,
        amount,
    })
}

#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::*;

    fn event(starts: &str, ends: Option<&str>, every: Option<(i32, &str)>) -> Option<Event> {
        Some(Event {
            id: 1,
            title: "Event".to_owned(),
            starts: dates::parse(starts)?,
            ends: ends.and_then(dates::parse),
            repeat_every: every.map(|(n, _)| n),
            repeat_unit: every.map(|(_, unit)| unit.to_owned()),
            repeat_on: None,
            place_id: None,
            place: None,
            amount: None,
            currency: "GBP".to_owned(),
        })
    }

    // The next occurrence: itself while it's on or to come; a repeating
    // one's next after that, a span counting while under way.
    #[test]
    fn the_next_occurrence_counts_one_under_way() -> Result<(), &'static str> {
        let day = |iso| dates::parse(iso).ok_or("date");
        let christmas = event("2020-12-25", None, Some((1, "year"))).ok_or("event")?;
        assert_eq!(christmas.next(day("2026-12-31")?), Some(day("2027-12-25")?));
        assert_eq!(
            christmas.next(day("2026-12-25")?),
            Some(day("2026-12-25")?),
            "today counts"
        );
        let trip = event("2027-02-03", Some("2027-02-08"), None).ok_or("event")?;
        assert_eq!(
            trip.next(day("2027-02-05")?),
            Some(day("2027-02-03")?),
            "under way"
        );
        assert_eq!(trip.next(day("2027-02-09")?), None, "over");
        let weekly = event("2026-12-01", Some("2026-12-02"), Some((1, "week"))).ok_or("event")?;
        assert_eq!(
            weekly.next(day("2026-12-09")?),
            Some(day("2026-12-08")?),
            "its second day"
        );
        assert_eq!(trip.when(trip.starts, day("2027-01-01")?), "3 Feb – 8 Feb");
        Ok(())
    }

    // A month's days: a yearly one's this year, a monthly one each month on
    // its day (the 31st clamped, not drifting), a span's every day, cut to
    // the month at either end.
    #[test]
    fn days_in_a_month_are_worked_out() -> Result<(), &'static str> {
        let day = |iso| dates::parse(iso).ok_or("date");
        let (first, last) = (day("2027-02-01")?, day("2027-02-28")?);
        let on =
            |e: Event| -> Vec<u8> { e.days(first, last).iter().map(|(d, _)| d.day()).collect() };
        assert_eq!(
            on(event("2020-02-14", None, Some((1, "year"))).ok_or("e")?),
            [14]
        );
        assert_eq!(
            on(event("2026-12-31", None, Some((1, "month"))).ok_or("e")?),
            [28]
        );
        assert_eq!(
            on(event("2027-01-31", None, Some((1, "month"))).ok_or("e")?),
            [28]
        );
        assert_eq!(
            on(event("2027-02-03", None, Some((1, "week"))).ok_or("e")?),
            [3, 10, 17, 24]
        );
        assert_eq!(
            on(event("2027-01-30", Some("2027-02-02"), None).ok_or("e")?),
            [1, 2],
            "under way"
        );
        assert_eq!(
            on(event("2027-02-26", Some("2027-03-02"), None).ok_or("e")?),
            [26, 27, 28]
        );
        assert_eq!(
            on(event("2027-01-29", Some("2027-01-30"), Some((1, "week"))).ok_or("e")?),
            [5, 6, 12, 13, 19, 20, 26, 27]
        );
        assert!(on(event("2027-03-01", None, None).ok_or("e")?).is_empty());
        assert!(
            on(event("2026-02-14", None, None).ok_or("e")?).is_empty(),
            "past"
        );
        let march = event("2027-01-31", None, Some((1, "month"))).ok_or("e")?;
        assert_eq!(
            march.days(day("2027-03-01")?, day("2027-03-31")?),
            [(day("2027-03-31")?, day("2027-03-31")?)]
        );
        // Stepping on from February's clamped 28th goes back to the 31st.
        let spanning = event("2027-01-31", Some("2027-02-02"), Some((1, "month"))).ok_or("e")?;
        let march: Vec<u8> = spanning
            .days(day("2027-03-01")?, day("2027-03-31")?)
            .iter()
            .map(|(d, _)| d.day())
            .collect();
        assert_eq!(march, [1, 2, 31], "no drift");
        Ok(())
    }

    #[test]
    fn a_draft_is_checked() -> Result<(), &'static str> {
        let draft = |starts: &str, ends: &str, unit: &str, every: &str, place: &str| Draft {
            title: "Trip".to_owned(),
            starts: starts.to_owned(),
            ends: ends.to_owned(),
            repeat_unit: unit.to_owned(),
            repeat_every: every.to_owned(),
            place: place.to_owned(),
            ..Draft::default()
        };
        let field = |d: Draft| check(&d, &[7], "GBP").err().map(|r| r.field);
        assert_eq!(field(draft("2027-02-03", "2027-02-08", "", "", "7")), None);
        assert_eq!(field(draft("", "", "", "", "")), Some("starts"));
        assert_eq!(
            field(draft("2027-02-03", "2027-02-01", "", "", "")),
            Some("ends")
        );
        assert_eq!(
            field(draft("2027-02-03", "", "fortnight", "1", "")),
            Some("repeat_unit")
        );
        assert_eq!(
            field(draft("2027-02-03", "", "year", "0", "")),
            Some("repeat_every")
        );
        assert_eq!(
            field(draft("2027-02-03", "", "", "", "8")),
            Some("place"),
            "not this account's"
        );
        assert_eq!(
            field(draft("2027-02-03", "2027-02-12", "week", "1", "")),
            Some("ends"),
            "overlapping"
        );
        assert_eq!(
            field(draft("2027-02-03", "2027-02-09", "week", "1", "")),
            None,
            "ends before the next"
        );
        assert_eq!(
            field(draft("2027-01-01", "2027-01-31", "month", "1", "")),
            Some("ends"),
            "February's shorter"
        );
        assert_eq!(
            field(draft("2027-01-31", "2027-02-27", "month", "1", "")),
            None
        );
        assert_eq!(
            field(draft("2027-03-01", "2028-02-29", "year", "1", "")),
            Some("ends"),
            "a leap year's longer"
        );
        let same_day = check(&draft("2027-02-03", "2027-02-03", "", "", ""), &[], "GBP")
            .map_err(|_| "refused")?;
        assert_eq!(
            same_day.ends, None,
            "ending the day it starts is a single day"
        );
        Ok(())
    }
}
