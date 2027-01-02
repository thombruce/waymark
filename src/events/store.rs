// Events in the database, each account's its own.
use super::model::{Checked, Event};
use crate::accounts::Owner;
use std::cmp::Reverse;
use std::collections::BTreeMap;

use time::Date;

use crate::dates;
use crate::db::{self, Error, Pool};

// The account's events, by start (the list sorts by next occurrence).
pub(super) async fn all(pool: &Pool, owner: Owner) -> Result<Vec<Event>, Error> {
    sqlx::query_as!(
        Event,
        r#"SELECT e.id, e.title, e.starts, e.ends, e.repeat_every, e.repeat_unit, e.repeat_on,
                  e.place_id, p.name::text AS "place?", e.amount, u.currency
           FROM events e LEFT JOIN places p ON p.id = e.place_id AND p.user_id = e.user_id
               JOIN users u ON u.id = e.user_id
           WHERE e.user_id = $1 ORDER BY e.starts, e.id"#,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// The account's events as a todo's picker lists them, "Birthday (3 Feb)"
// (titles needn't be unique): what's coming up by when it next is, then
// what's past, latest first, as /events has them.
pub async fn choices(pool: &Pool, owner: Owner) -> Result<Vec<(i64, String)>, Error> {
    let today = dates::today();
    let mut events: Vec<_> = all(pool, owner)
        .await?
        .into_iter()
        .map(|event| (event.next(today), event))
        .collect();
    events.sort_by_key(|(next, event)| (next.is_none(), *next, Reverse((event.starts, event.id))));
    Ok(events
        .into_iter()
        .map(|(next, event)| {
            let when = dates::label(next.unwrap_or(event.starts), today);
            (event.id, format!("{} ({when})", event.title))
        })
        .collect())
}

// An event on a day, as the calendar shows it: its id, title and amount
// said ("+£2,400.00"), if it has one.
pub struct DayEvent {
    pub id: i64,
    pub title: String,
    pub money: Option<String>,
}

// The account's events on each day from `first` to `last` (`DayEvent`s),
// by when that occurrence started (a span under way first), then id (the
// calendar's). ponytail: every event read and worked out in Rust for each
// month (about 15µs one, debug); filter in SQL (`starts <= last`, and
// one-offs ended before `first`) if accounts hold thousands.
pub async fn on_days(
    pool: &Pool,
    owner: Owner,
    first: Date,
    last: Date,
) -> Result<BTreeMap<Date, Vec<DayEvent>>, Error> {
    let mut days: BTreeMap<Date, Vec<(Date, DayEvent)>> = BTreeMap::new();
    for event in all(pool, owner).await? {
        for (day, occurrence) in event.days(first, last) {
            days.entry(day).or_default().push((
                occurrence,
                DayEvent {
                    id: event.id,
                    title: event.title.clone(),
                    money: event.money(),
                },
            ));
        }
    }
    Ok(days
        .into_iter()
        .map(|(day, mut events)| {
            events.sort_by_key(|(occurrence, event)| (*occurrence, event.id));
            (day, events.into_iter().map(|(_, event)| event).collect())
        })
        .collect())
}

pub(super) async fn find(pool: &Pool, owner: Owner, id: i64) -> Result<Option<Event>, Error> {
    sqlx::query_as!(
        Event,
        r#"SELECT e.id, e.title, e.starts, e.ends, e.repeat_every, e.repeat_unit, e.repeat_on,
                  e.place_id, p.name::text AS "place?", e.amount, u.currency
           FROM events e LEFT JOIN places p ON p.id = e.place_id AND p.user_id = e.user_id
               JOIN users u ON u.id = e.user_id
           WHERE e.id = $1 AND e.user_id = $2"#,
        id,
        owner.id()
    )
    .fetch_optional(pool)
    .await
}

// A new event: its id.
pub(super) async fn insert(pool: &Pool, owner: Owner, event: &Checked) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO events (user_id, title, starts, ends, repeat_every, repeat_unit, place_id, amount,
                             repeat_on)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        owner.id(),
        event.title,
        event.starts,
        event.ends,
        event.repeat.map(|(every, _)| every),
        event.repeat.map(|(_, unit)| unit),
        event.place,
        event.amount,
        event.repeat_on
    )
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

// False if it's gone (or another account's).
pub(super) async fn update(
    pool: &Pool,
    owner: Owner,
    id: i64,
    event: &Checked,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let saved = sqlx::query!(
        "UPDATE events SET title = $1, starts = $2, ends = $3, repeat_every = $4,
                repeat_unit = $5, place_id = $6, amount = $9, repeat_on = $10
         WHERE id = $7 AND user_id = $8",
        event.title,
        event.starts,
        event.ends,
        event.repeat.map(|(every, _)| every),
        event.repeat.map(|(_, unit)| unit),
        event.place,
        id,
        owner.id(),
        event.amount,
        event.repeat_on
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(saved.rows_affected() > 0)
}

pub(super) async fn remove(pool: &Pool, owner: Owner, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    sqlx::query!(
        "DELETE FROM events WHERE id = $1 AND user_id = $2",
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
