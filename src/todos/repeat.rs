// Repeating todos: a rule ("every 2 weeks", "a week after done") and the
// date it gives the next copy, made when one is ticked (`todos::set_done`).
// "Every" counts from the due date, each slot owed (ticked late, the next
// is the slot after the copy's own date, overdue too if that's past), or
// skipping slots missed while late; months keep the series' day (the 31st,
// clamped in shorter months, never drifting); "after done" counts from the
// day it's ticked.
use time::{Date, Month};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    // Every N units from the due date, each one owed (rent).
    Due,
    // Every N units from the due date, missed ones skipped (bins).
    Skip,
    // N units after it's done.
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeat {
    pub every: i64,
    pub unit: Unit,
    pub from: From,
    // Months and years on the month's last day (`repeat_on = 'last'`),
    // whatever day the series started on: day 31, clamped.
    pub last: bool,
}

// The longest interval offered: a little under three years of days.
pub const MAX_EVERY: i64 = 999;

impl Unit {
    pub const ALL: [Self; 4] = [Self::Day, Self::Week, Self::Month, Self::Year];

    pub const fn column(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.column() == text)
    }

    // Months or years: a day of the month to keep.
    pub const fn counts_months(self) -> bool {
        matches!(self, Self::Month | Self::Year)
    }
}

impl From {
    pub const fn column(self) -> &'static str {
        match self {
            Self::Due => "due",
            Self::Skip => "skip",
            Self::Done => "done",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [Self::Due, Self::Skip, Self::Done]
            .into_iter()
            .find(|from| from.column() == text)
    }
}

impl Repeat {
    // From the stored columns; None unless the first three are there and
    // make sense. `on`: "last" for the month's last day (months and years
    // only), else none.
    pub fn from_columns(
        every: Option<i64>,
        unit: Option<&str>,
        from: Option<&str>,
        on: Option<&str>,
    ) -> Option<Self> {
        let every = every.filter(|every| (1..=MAX_EVERY).contains(every))?;
        let unit = Unit::parse(unit?)?;
        Some(Self {
            every,
            unit,
            from: From::parse(from?)?,
            last: on == Some("last") && unit.counts_months(),
        })
    }

    // Its `repeat_on` column: "last", or none.
    pub const fn on_column(self) -> Option<&'static str> {
        if self.last { Some("last") } else { None }
    }

    // "every week", "every 2 months", "a week after done", "3 days after
    // done".
    pub fn label(self) -> String {
        let unit = self.unit.column();
        let amount = if self.every == 1 {
            match self.from {
                From::Due | From::Skip => unit.to_owned(),
                From::Done => format!("a {unit}"),
            }
        } else {
            format!("{} {unit}s", self.every)
        };
        let on = if self.last { ", on its last day" } else { "" };
        match self.from {
            From::Due => format!("every {amount}{on}"),
            From::Skip => format!("every {amount}{on}, missed ones skipped"),
            From::Done => format!("{amount} after done"),
        }
    }

    // The next copy's due date. `due` is the copy ticked's (none, for
    // "every", counts as today), `day` the series' day of the month (for
    // months and years), `today` when it's ticked. None only past the end
    // of the calendar.
    pub fn next(self, due: Option<Date>, day: u8, today: Date) -> Option<Date> {
        // The last day: 31, clamped to each month's end.
        let day = if self.last { 31 } else { day };
        match self.from {
            From::Done => self.step(today, 1, today.day()),
            // The slot after its own date, however late it's ticked.
            From::Due => self.step(due.unwrap_or(today), 1, day),
            From::Skip => {
                let due = due.unwrap_or(today);
                // The first slot after the due date that's also after today:
                // early, the next one; late, missed ones skipped. From the
                // slot just before today's, worked out (so an old date, an
                // event's from years back, takes a step or two, not one per
                // interval since).
                let start = self.slots_before(due, today.max(due)).unwrap_or(1).max(1);
                (start..=start.saturating_add(100))
                    .map_while(|k| self.step(due, k, day))
                    .find(|slot| *slot > due && *slot > today)
            }
        }
    }

    // The dates a series' copies will come on after the open one's (`due`),
    // from `since` through `until`: what ticking each on its day would make
    // (`next`, the series' day as `roll` works it out from `first`, the
    // series' first copy's date), starting from what ticking now makes, so
    // an owed one overdue projects the slots it still owes. None for "after
    // done", whose dates wait on the tick. ponytail: 10,000 steps at most
    // (a daily series owed 27 years back); projected, never stored.
    pub fn upcoming(
        self,
        due: Date,
        first: Option<Date>,
        today: Date,
        (since, until): (Date, Date),
    ) -> Vec<Date> {
        if self.from == From::Done {
            return Vec::new();
        }
        let mut next = self.next(Some(due), series_day(Some(due), first, today), today);
        let mut dates = Vec::new();
        for _ in 0..10_000 {
            let Some(date) = next.filter(|date| *date <= until) else {
                break;
            };
            if date >= since {
                dates.push(date);
            }
            next = self.next(Some(date), series_day(Some(date), first, date), date);
        }
        dates
    }

    // About how many intervals from `from` to `to`, rounded down, less one
    // (a month's slot on a clamped day can fall either side of `to` in its
    // month): a count of slots all on or before `to`.
    fn slots_before(self, from: Date, to: Date) -> Option<i64> {
        let (span, per) = match self.unit {
            Unit::Day => (julian(to).checked_sub(julian(from))?, self.every),
            Unit::Week => (
                julian(to).checked_sub(julian(from))?,
                self.every.checked_mul(7)?,
            ),
            Unit::Month => (months(to)?.checked_sub(months(from)?)?, self.every),
            Unit::Year => (
                months(to)?.checked_sub(months(from)?)?,
                self.every.checked_mul(12)?,
            ),
        };
        span.checked_div(per)?.checked_sub(1)
    }

    // `k` intervals on from `from`, months and years on `day` (clamped).
    fn step(self, from: Date, k: i64, day: u8) -> Option<Date> {
        let count = self.every.checked_mul(k)?;
        match self.unit {
            Unit::Day => add_days(from, count),
            Unit::Week => add_days(from, count.checked_mul(7)?),
            Unit::Month => add_months(from, count, day),
            Unit::Year => add_months(from, count.checked_mul(12)?, day),
        }
    }
}

// The day of the month a series keeps (for months and years): the ticked
// copy's, so a date moved by hand sticks; but a copy on its month's last
// day, when the series' first was later in the month, was clamped (the
// 31st in February) and goes back to the first's day.
pub fn series_day(due: Option<Date>, first: Option<Date>, today: Date) -> u8 {
    let Some(due) = due else {
        return first.map_or_else(|| today.day(), Date::day);
    };
    let last = due.month().length(due.year());
    match first.map(Date::day) {
        Some(day) if due.day() == last && day > last => day,
        _ => due.day(),
    }
}

fn julian(date: Date) -> i64 {
    i64::from(date.to_julian_day())
}

// Months since year 0, for counting months between dates.
fn months(date: Date) -> Option<i64> {
    i64::from(date.year())
        .checked_mul(12)?
        .checked_add(i64::from(u8::from(date.month())))
}

fn add_days(date: Date, days: i64) -> Option<Date> {
    let julian = i64::from(date.to_julian_day()).checked_add(days)?;
    Date::from_julian_day(i32::try_from(julian).ok()?).ok()
}

// `months` on from `date`'s month, on `day` or the month's last if shorter.
fn add_months(date: Date, months: i64, day: u8) -> Option<Date> {
    let index = i64::from(date.year())
        .checked_mul(12)?
        .checked_add(i64::from(u8::from(date.month())))?
        .checked_sub(1)?
        .checked_add(months)?;
    let year = i32::try_from(index.div_euclid(12)).ok()?;
    let month = Month::try_from(u8::try_from(index.rem_euclid(12)).ok()?.checked_add(1)?).ok()?;
    let day = day.min(month.length(year)).max(1);
    Date::from_calendar_date(year, month, day).ok()
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{From, Repeat, Unit};
    use crate::dates::parse;

    type TestResult = Result<(), &'static str>;

    fn every(every: i64, unit: Unit) -> Repeat {
        Repeat {
            every,
            unit,
            from: From::Due,
            last: false,
        }
    }

    fn skipping(every: i64, unit: Unit) -> Repeat {
        Repeat {
            every,
            unit,
            from: From::Skip,
            last: false,
        }
    }

    // Owed: ticked late, the slot after its own date (overdue too), so
    // none goes missing; early or on time, the same as skipping.
    #[test]
    fn every_owes_each_slot() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let monthly = every(1, Unit::Month);
        assert_eq!(
            monthly.next(Some(d("2027-03-01")?), 1, d("2027-04-10")?),
            Some(d("2027-04-01")?)
        );
        assert_eq!(
            monthly.next(Some(d("2027-03-01")?), 1, d("2027-02-27")?),
            Some(d("2027-04-01")?)
        );
        // The 31st clamped, then back.
        assert_eq!(
            monthly.next(Some(d("2027-02-28")?), 31, d("2027-05-02")?),
            Some(d("2027-03-31")?)
        );
        // Undated: from today.
        assert_eq!(
            every(3, Unit::Day).next(None, 1, d("2026-12-29")?),
            Some(d("2027-01-01")?)
        );
        Ok(())
    }

    #[test]
    fn every_counts_from_the_due_date_skipping_missed_slots() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let weekly = skipping(1, Unit::Week);
        // On time, or early: the next slot.
        assert_eq!(
            weekly.next(Some(d("2026-12-29")?), 29, d("2026-12-29")?),
            Some(d("2027-01-05")?)
        );
        assert_eq!(
            weekly.next(Some(d("2026-12-29")?), 29, d("2026-12-27")?),
            Some(d("2027-01-05")?)
        );
        // Two weeks late: the first slot after today, on the same weekday.
        assert_eq!(
            weekly.next(Some(d("2026-12-01")?), 1, d("2026-12-16")?),
            Some(d("2026-12-22")?)
        );
        // Undated: from today.
        assert_eq!(
            skipping(3, Unit::Day).next(None, 1, d("2026-12-29")?),
            Some(d("2027-01-01")?)
        );
        Ok(())
    }

    #[test]
    fn months_keep_the_series_day() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let monthly = every(1, Unit::Month);
        // The 31st: clamped in February, back on the 31st in March.
        assert_eq!(
            monthly.next(Some(d("2027-01-31")?), 31, d("2027-01-31")?),
            Some(d("2027-02-28")?)
        );
        assert_eq!(
            monthly.next(Some(d("2027-02-28")?), 31, d("2027-02-28")?),
            Some(d("2027-03-31")?)
        );
        // Years: 29 Feb on 28 Feb in common years.
        let yearly = every(1, Unit::Year);
        assert_eq!(
            yearly.next(Some(d("2028-02-29")?), 29, d("2028-02-29")?),
            Some(d("2029-02-28")?)
        );
        // Across the year's end.
        assert_eq!(
            every(2, Unit::Month).next(Some(d("2026-11-15")?), 15, d("2026-11-15")?),
            Some(d("2027-01-15")?)
        );
        Ok(())
    }

    #[test]
    fn after_done_counts_from_today() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let after = Repeat {
            every: 1,
            unit: Unit::Week,
            from: From::Done,
            last: false,
        };
        assert_eq!(
            after.next(Some(d("2026-12-01")?), 1, d("2026-12-29")?),
            Some(d("2027-01-05")?)
        );
        assert_eq!(
            after.next(None, 1, d("2026-12-29")?),
            Some(d("2027-01-05")?)
        );
        Ok(())
    }

    #[test]
    fn a_series_keeps_its_day_unless_moved() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let today = d("2026-12-29")?;
        // Moved by hand from the 15th to the 20th: the 20th from now on.
        assert_eq!(
            super::series_day(Some(d("2027-01-20")?), Some(d("2026-12-15")?), today),
            20
        );
        // Clamped to February's last day: back to the 31st.
        assert_eq!(
            super::series_day(Some(d("2027-02-28")?), Some(d("2027-01-31")?), today),
            31
        );
        // On a month's last day by choice (the first was earlier): kept.
        assert_eq!(
            super::series_day(Some(d("2027-02-28")?), Some(d("2027-01-15")?), today),
            28
        );
        // No first (deleted): its own; undated: the first's, else today's.
        assert_eq!(super::series_day(Some(d("2027-03-31")?), None, today), 31);
        assert_eq!(super::series_day(None, Some(d("2027-01-15")?), today), 15);
        assert_eq!(super::series_day(None, None, today), 29);
        Ok(())
    }

    #[test]
    fn rules_read_naturally() {
        assert_eq!(every(1, Unit::Week).label(), "every week");
        assert_eq!(every(2, Unit::Month).label(), "every 2 months");
        assert_eq!(
            skipping(1, Unit::Week).label(),
            "every week, missed ones skipped"
        );
        let after = |every| Repeat {
            every,
            unit: Unit::Day,
            from: From::Done,
            last: false,
        };
        assert_eq!(after(1).label(), "a day after done");
        assert_eq!(after(3).label(), "3 days after done");
        assert_eq!(
            Repeat::from_columns(Some(0), Some("week"), Some("due"), None),
            None
        );
        assert_eq!(
            Repeat::from_columns(Some(1), Some("fortnight"), Some("due"), None),
            None
        );
        assert_eq!(
            Repeat::from_columns(Some(2), Some("week"), Some("due"), None),
            Some(every(2, Unit::Week))
        );
    }

    // Working out the slot before today's gives what stepping from the due
    // date one interval at a time would, in every unit, from dates long
    // past (an event's from 1700) to now, months on a clamped day too.
    #[test]
    fn next_from_long_ago_is_what_stepping_gives() -> TestResult {
        let today = parse("2026-12-31").ok_or("date")?;
        let stepped = |rule: Repeat, due, day| {
            (1..=2_000_000_i64)
                .map_while(|k| rule.step(due, k, day))
                .find(|slot| *slot > due && *slot > today)
        };
        for (due, rule) in [
            ("1700-01-01", skipping(1, Unit::Day)),
            ("0001-01-01", skipping(1, Unit::Week)),
            ("1700-01-31", skipping(1, Unit::Month)),
            ("1904-02-29", skipping(1, Unit::Year)),
            ("2026-12-31", skipping(3, Unit::Day)),
            ("2026-11-30", skipping(2, Unit::Month)),
            ("2027-05-01", skipping(1, Unit::Month)),
            ("2025-12-31", skipping(1, Unit::Year)),
        ] {
            let due = parse(due).ok_or("date")?;
            let day = due.day();
            assert_eq!(
                rule.next(Some(due), day, today),
                stepped(rule, due, day),
                "{due} {rule:?}"
            );
        }
        Ok(())
    }

    // Projected: a monthly rent owed since March, in April, is still due on
    // the 1st (April's) then May's; skipping, only after today; the 31st
    // clamped then back; nothing after done, or past the window.
    #[test]
    fn upcoming_is_what_ticking_would_make() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let window = |a, b| Ok::<_, &str>((d(a)?, d(b)?));
        let today = d("2027-04-10")?;
        let monthly = every(1, Unit::Month);
        assert_eq!(
            monthly.upcoming(
                d("2027-03-01")?,
                None,
                today,
                window("2027-04-01", "2027-05-31")?
            ),
            [d("2027-04-01")?, d("2027-05-01")?]
        );
        assert_eq!(
            skipping(1, Unit::Month).upcoming(
                d("2027-03-01")?,
                None,
                today,
                window("2027-04-01", "2027-05-31")?
            ),
            [d("2027-05-01")?]
        );
        assert_eq!(
            monthly.upcoming(
                d("2027-01-31")?,
                Some(d("2027-01-31")?),
                d("2027-01-31")?,
                window("2027-02-01", "2027-04-30")?
            ),
            [d("2027-02-28")?, d("2027-03-31")?, d("2027-04-30")?]
        );
        // An open copy clamped to 28 Feb in a series from the 31st: back to
        // the 31st from its first step.
        assert_eq!(
            monthly.upcoming(
                d("2027-02-28")?,
                Some(d("2027-01-31")?),
                d("2027-02-28")?,
                window("2027-03-01", "2027-03-31")?
            ),
            [d("2027-03-31")?]
        );
        let after = Repeat {
            every: 1,
            unit: Unit::Week,
            from: From::Done,
            last: false,
        };
        assert!(
            after
                .upcoming(today, None, today, window("2027-04-01", "2027-05-31")?)
                .is_empty()
        );
        // A weekly one, in its window only (the 17th before it, 1 May after).
        assert_eq!(
            every(1, Unit::Week).upcoming(
                d("2027-04-10")?,
                None,
                today,
                window("2027-04-20", "2027-04-30")?
            ),
            [d("2027-04-24")?]
        );
        Ok(())
    }

    // On the month's last day: from 30 April, 31 May then 30 June (not the
    // 30th every month); yearly from 28 Feb 2027, 29 Feb 2028; owed or
    // skipping alike; only months and years read it from the column.
    #[test]
    fn the_last_day_keeps_to_each_months_end() -> TestResult {
        let d = |text| parse(text).ok_or("date");
        let last = |every, unit, from| Repeat {
            every,
            unit,
            from,
            last: true,
        };
        let monthly = last(1, Unit::Month, From::Due);
        assert_eq!(
            monthly.next(Some(d("2027-04-30")?), 30, d("2027-04-30")?),
            Some(d("2027-05-31")?)
        );
        assert_eq!(
            monthly.next(Some(d("2027-05-31")?), 30, d("2027-05-31")?),
            Some(d("2027-06-30")?)
        );
        assert_eq!(
            last(1, Unit::Month, From::Skip).next(Some(d("2027-04-30")?), 30, d("2027-06-10")?),
            Some(d("2027-06-30")?)
        );
        assert_eq!(
            last(1, Unit::Year, From::Due).next(Some(d("2027-02-28")?), 28, d("2027-02-28")?),
            Some(d("2028-02-29")?)
        );
        assert_eq!(monthly.label(), "every month, on its last day");
        assert_eq!(
            Repeat::from_columns(Some(1), Some("week"), Some("due"), Some("last")).map(|r| r.last),
            Some(false),
            "weeks have no month's end"
        );
        assert_eq!(
            Repeat::from_columns(Some(1), Some("month"), Some("due"), Some("last")),
            Some(monthly)
        );
        Ok(())
    }
}
