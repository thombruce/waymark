// The calendar at /calendar: a month of events (each day they're on,
// repeats worked out) and todos by their due dates. On a wide
// screen, a month grid (a table: a caption for the month, a column per
// weekday, a row per week; today marked aria-current="date"); on a narrow
// one, the same month as an agenda, the days with either in a list. Both are
// in the page and CSS shows one. Weeks start on Monday.
use std::collections::BTreeMap;

use crate::accounts::Owner;
use crate::db::Pool;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use maud::{Markup, html};
use serde::Deserialize;
use sherwood::ScreenContext;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use sherwood::{SiteContent, page};
use time::Date;

use crate::dates;
use crate::todos::{self, Todo};

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

// The calendar's route and nav entry.
pub fn mount(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    use axum::routing::get;
    use sherwood::accounts::signed_in;
    site.route("/calendar", signed_in(get(show)))
        .nav("/calendar", "Calendar")
}

// This month's agenda over SSH, for visitors signed in by a key.
pub fn terminal(site: sherwood::Site<Pool>) -> sherwood::Site<Pool> {
    site.screen("/calendar", text)
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Month {
    // `2026-12`; anything else (or nothing) is this month.
    month: String,
}

// GET /calendar[?month=2026-12]
pub async fn show(
    State(pool): State<Pool>,
    owner: Owner,
    content: SiteContent,
    Query(query): Query<Month>,
) -> Response {
    let today = dates::today();
    let first = first_of(&query.month).unwrap_or_else(|| start_of(today));
    let last = end_of(first);
    let read = async {
        let todos = todos::due_between(&pool, owner, first, last).await?;
        Ok::<_, crate::db::Error>((
            todos,
            crate::events::on_days(&pool, owner, first, last).await?,
            todos::repeating(&pool, owner).await?,
        ))
    };
    match read.await {
        Ok((todos, events, repeating)) => {
            let expected = projected(&repeating, today, (first, last));
            let body = calendar(first, last, today, &todos, &events, &expected);
            let title = month_name(first);
            Html(page(&title, &body, &content)).into_response()
        }
        Err(err) => {
            tracing::error!("reading the calendar: {err}");
            let body = html! { h1 { "Calendar" } p role="alert" { (todos::UNAVAILABLE) } };
            let page = page("Calendar", &body, &content);
            (StatusCode::INTERNAL_SERVER_ERROR, Html(page)).into_response()
        }
    }
}

// The first of the month a `YYYY-MM` names, if it's real.
fn first_of(month: &str) -> Option<Date> {
    dates::parse(&format!("{}-01", month.trim()))
}

fn start_of(date: Date) -> Date {
    date.replace_day(1).unwrap_or(date)
}

fn end_of(first: Date) -> Date {
    first
        .replace_day(first.month().length(first.year()))
        .unwrap_or(first)
}

// `2026-12`, as the month links carry it.
fn month_param(first: Date) -> String {
    format!("{:04}-{:02}", first.year(), u8::from(first.month()))
}

// "December 2026".
fn month_name(first: Date) -> String {
    format!("{} {}", first.month(), first.year())
}

// "Tue 30 Dec", for the agenda.
pub fn day_name(date: Date, today: Date) -> String {
    let weekday: String = date.weekday().to_string().chars().take(3).collect();
    format!("{weekday} {}", dates::label(date, today))
}

// The month's days in weeks of seven, Monday first, with None for the days
// before the 1st and after the last in its first and last weeks.
fn weeks(first: Date) -> Vec<Vec<Option<Date>>> {
    let offset = usize::from(first.weekday().number_days_from_monday());
    let mut days: Vec<Option<Date>> = vec![None; offset];
    let mut day = Some(first);
    while let Some(date) = day.filter(|date| date.month() == first.month()) {
        days.push(Some(date));
        day = date.next_day();
    }
    while !days.len().is_multiple_of(7) {
        days.push(None);
    }
    days.chunks(7).map(<[Option<Date>]>::to_vec).collect()
}

// The month's todos by due date (a sub-task's own or its parent's), in due
// order.
fn by_day(todos: &[Todo]) -> BTreeMap<Date, Vec<&Todo>> {
    let mut days: BTreeMap<Date, Vec<&Todo>> = BTreeMap::new();
    for todo in todos {
        if let Some(due) = todo.effective_due {
            days.entry(due).or_default().push(todo);
        }
    }
    days
}

// A day's events: id, title and amount said (`events::on_days`).
type Events = BTreeMap<Date, Vec<crate::events::DayEvent>>;

// Each day's projected copies of repeating todos (`todos::Repeating`), in
// the list's order.
type Expected<'a> = BTreeMap<Date, Vec<&'a todos::Repeating>>;

fn projected(repeating: &[todos::Repeating], today: Date, window: (Date, Date)) -> Expected<'_> {
    let mut days: Expected<'_> = BTreeMap::new();
    for todo in repeating {
        for day in todo.upcoming(today, window) {
            days.entry(day).or_default().push(todo);
        }
    }
    days
}

fn calendar(
    first: Date,
    last: Date,
    today: Date,
    todos: &[Todo],
    events: &Events,
    expected: &Expected<'_>,
) -> Markup {
    let days = by_day(todos);
    // The agenda's days: any with an event, a todo or one expected.
    let agenda: std::collections::BTreeSet<Date> = days
        .keys()
        .chain(events.keys())
        .chain(expected.keys())
        .copied()
        .collect();
    // No months before year 1 (dates start there).
    let previous = first
        .previous_day()
        .map(start_of)
        .filter(|date| date.year() >= 1);
    let next = last.next_day();
    let this_month = start_of(today);
    html! {
        h1 { "Calendar" }
        // A list in the nav, which Drizzle lays out as a row.
        nav aria-label="Months" {
            ul {
                @if let Some(previous) = previous {
                    li {
                        a href=(format!("/calendar?month={}", month_param(previous))) rel="prev" {
                            span aria-hidden="true" { "← " } (month_name(previous))
                        }
                    }
                }
                @if first != this_month {
                    li { a href="/calendar" { "This month" } }
                }
                @if let Some(next) = next {
                    li {
                        a href=(format!("/calendar?month={}", month_param(next))) rel="next" {
                            (month_name(next)) span aria-hidden="true" { " →" }
                        }
                    }
                }
            }
        }
        div id="calendar" {
            table class="wide" {
                caption { (month_name(first)) }
                thead { tr { @for day in WEEKDAYS { th scope="col" { (day) } } } }
                tbody {
                    @for week in weeks(first) {
                        tr {
                            @for day in week {
                                @match day {
                                    Some(date) => td aria-current=[(date == today).then_some("date")] {
                                        time datetime=(date) { (date.day()) }
                                        (day_events(events.get(&date), true))
                                        (day_todos(days.get(&date), true))
                                        (day_expected(expected.get(&date), true))
                                    },
                                    None => td {},
                                }
                            }
                        }
                    }
                }
            }
        }
        section id="agenda" aria-labelledby="agenda-month" {
            h2 id="agenda-month" { (month_name(first)) }
            @if agenda.is_empty() {
                p { "Nothing on in " (first.month()) "." }
            } @else {
                ul {
                    @for day in &agenda {
                        li {
                            time datetime=(day)
                                aria-current=[(*day == today).then_some("date")] {
                                (day_name(*day, today))
                            }
                            (day_events(events.get(day), false))
                            (day_todos(days.get(day), false))
                            (day_expected(expected.get(day), false))
                        }
                    }
                }
            }
        }
    }
}

// A day's events, each linking to its page, a list of their own (named, so
// it's heard apart from the todos'), cut to fit in the grid as todos are.
fn day_events(events: Option<&Vec<crate::events::DayEvent>>, cut: bool) -> Markup {
    html! {
        @if let Some(events) = events {
            ul aria-label="Events" data-events {
                @for event in events {
                    li {
                        a href=(format!("/events/{}", event.id)) title=[cut.then_some(&event.title)] {
                            (event.title)
                        }
                        @if let Some(money) = &event.money {
                            " " small data-amount { (money) }
                        }
                    }
                }
            }
        }
    }
}

// A day's todos, each linking to its edit page; done ones marked. In the
// grid (`cut`), titles are cut short to fit, so each carries its full text
// as a `title` for hover; the agenda's wrap instead.
fn day_todos(todos: Option<&Vec<&Todo>>, cut: bool) -> Markup {
    html! {
        @if let Some(todos) = todos {
            ul {
                @for todo in todos {
                    li {
                        a href=(format!("/todos/{}/edit", todo.id))
                            title=[cut.then(|| todo.label())] {
                            @if todo.done { s { (todo.label()) } } @else { (todo.label()) }
                        }
                        @if let Some(money) = todo.money() {
                            " " small data-amount { (money) }
                        }
                    }
                }
            }
        }
    }
}

// A day's projected copies: not tickable (none exists yet), quieter, each
// linking to its open copy's edit page; a list named "Expected", so it's
// heard apart from the todos (the ↻ isn't read out).
fn day_expected(todos: Option<&Vec<&todos::Repeating>>, cut: bool) -> Markup {
    html! {
        @if let Some(todos) = todos {
            ul aria-label="Expected" data-projected {
                @for todo in todos {
                    li {
                        a href=(format!("/todos/{}/edit", todo.id)) title=[cut.then_some(&todo.title)] {
                            span aria-hidden="true" { "↻ " }
                            // Heard as such where a list's name isn't read.
                            span class="visually-hidden" { "Expected: " }
                            (todo.title)
                        }
                        @if let Some(money) = todo.money() {
                            " " small data-amount { (money) }
                        }
                    }
                }
            }
        }
    }
}

// The calendar over SSH: this month's agenda (the screen has no state of its
// own to page through months with; the web does that).
pub async fn text(ctx: ScreenContext<Pool>) -> Result<Text<'static>, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Text::from(crate::accounts::SSH_SIGN_IN));
    };
    let today = dates::today();
    let first = start_of(today);
    let todos = todos::due_between(&pool, owner, first, end_of(first)).await?;
    let events = crate::events::on_days(&pool, owner, first, end_of(first)).await?;
    let repeating = todos::repeating(&pool, owner).await?;
    let expected = projected(&repeating, today, (first, end_of(first)));
    let days = by_day(&todos);
    let agenda: std::collections::BTreeSet<Date> = days
        .keys()
        .chain(events.keys())
        .chain(expected.keys())
        .copied()
        .collect();
    let dim = Style::default().add_modifier(Modifier::DIM);
    let mut lines = vec![
        Line::styled(
            month_name(first),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            "This month's events, todos by due date, and repeats expected (↻).",
            dim,
        ),
        Line::default(),
    ];
    if agenda.is_empty() {
        lines.push(Line::from(format!("Nothing on in {}.", first.month())));
    }
    for day in &agenda {
        let name = day_name(*day, today);
        lines.push(Line::styled(
            name,
            Style::default().add_modifier(Modifier::BOLD),
        ));
        for event in events.get(day).into_iter().flatten() {
            let money = event
                .money
                .as_ref()
                .map_or_else(String::new, |money| format!(" · {money}"));
            lines.push(Line::from(format!("  ◆ {}{money}", event.title)));
        }
        for todo in days.get(day).into_iter().flatten() {
            let mark = if todo.done { "☑" } else { "☐" };
            let money = todo
                .money()
                .map_or_else(String::new, |money| format!(" · {money}"));
            let line = format!("  #{} {mark} {}{money}", todo.id, todo.label());
            lines.push(if todo.done {
                Line::styled(line, dim.add_modifier(Modifier::CROSSED_OUT))
            } else {
                Line::from(line)
            });
        }
        // Expected: no number, as there's nothing yet to act on.
        for todo in expected.get(day).into_iter().flatten() {
            let money = todo
                .money()
                .map_or_else(String::new, |money| format!(" · {money}"));
            lines.push(Line::styled(format!("  ↻ {}{money}", todo.title), dim));
        }
    }
    Ok(Text::from(lines))
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{end_of, first_of, month_param, weeks};
    use crate::dates::parse;

    type TestResult = Result<(), &'static str>;

    #[test]
    fn months_are_named_by_year_and_month() -> TestResult {
        let december = first_of("2026-12").ok_or("2026-12")?;
        assert_eq!(december, parse("2026-12-01").ok_or("date")?);
        assert_eq!(end_of(december), parse("2026-12-31").ok_or("date")?);
        assert_eq!(end_of(first_of("2028-02").ok_or("2028-02")?).day(), 29);
        assert_eq!(
            month_param(first_of("2027-01").ok_or("2027-01")?),
            "2027-01"
        );
        for bad in ["2026-13", "2026", "", "December", "2026-12-05"] {
            assert!(first_of(bad).is_none(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn weeks_start_on_monday_and_fill_with_blanks() -> TestResult {
        // December 2026 starts on a Tuesday: one blank, then 31 days, then
        // three blanks to finish the fifth week.
        let december = weeks(first_of("2026-12").ok_or("2026-12")?);
        assert_eq!(december.len(), 5);
        let first_week = december.first().ok_or("week")?;
        assert_eq!(first_week.first(), Some(&None));
        assert_eq!(
            first_week.get(1).copied().flatten().map(time::Date::day),
            Some(1)
        );
        let last_week = december.last().ok_or("week")?;
        assert_eq!(
            last_week.get(3).copied().flatten().map(time::Date::day),
            Some(31)
        );
        assert_eq!(last_week.get(4), Some(&None));
        // February 2027 starts on a Monday and has 28 days: four full weeks.
        let february = weeks(first_of("2027-02").ok_or("2027-02")?);
        assert_eq!(february.len(), 4);
        assert!(february.iter().flatten().all(Option::is_some));
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_this_months_agenda() -> crate::testing::TestResult {
        let pool = crate::testing::database().await?;
        let today = crate::dates::today();
        crate::todos::insert(&pool, crate::testing::ADA, "Today's thing", Some(today)).await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Undated", None).await?;
        crate::testing::exec(
            &pool,
            &format!("INSERT INTO events (user_id, title, starts) VALUES (1, 'Party', '{today}')"),
        )
        .await?;
        let text = super::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
        let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines.first(),
            Some(&super::month_name(super::start_of(today)))
        );
        assert_eq!(
            lines.last().map(String::as_str),
            Some("  #1 ☐ Today's thing")
        );
        // With its amount, when it has one.
        crate::testing::exec(&pool, "UPDATE todos SET amount = -999 WHERE id = 1").await?;
        let text = super::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
        let last = text.lines.last().map(ToString::to_string);
        assert_eq!(last.as_deref(), Some("  #1 ☐ Today's thing · £9.99"));
        let party = lines.iter().position(|l| l == "  ◆ Party");
        assert!(
            party.is_some_and(|at| lines
                .get(at + 1)
                .is_some_and(|l| l.contains("Today's thing"))),
            "{lines:?}"
        );
        assert!(!lines.iter().any(|l| l.contains("Undated")), "{lines:?}");
        Ok(())
    }
}
