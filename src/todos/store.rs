// Todos in the database: every query and write (the SQL lives here, not in
// handlers). `select_todos!` reads `Todo`s; `is_history!`/`current!` keep a
// repeating todo's history out.
use std::collections::HashSet;

use sqlx::{SqliteConnection, SqlitePool};
use time::Date;

use super::model::{Direction, Todo, Where};
use crate::dates;
use crate::todos::repeat::Repeat;

// The query reading `Todo`s, with their place's name and their parent; the
// rest of the statement (WHERE, ORDER BY) appended.
macro_rules! select_todos {
    ($($rest:tt)*) => {
        concat!(
            "SELECT t.id, t.title, t.done, t.due, t.place_id, p.name AS place,
                    t.parent_id, pt.title AS parent, COALESCE(t.due, pt.due) AS effective_due,
                    t.kind_id, k.name AS kind,
                    CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
                        ELSE t.place_id END AS effective_place_id,
                    pp.name AS parent_place, pk.name AS parent_kind,
                    t.repeat_every, t.repeat_unit, t.repeat_from, t.series_id,
                    (SELECT group_concat(g.name, ' ') FROM todo_tags tt JOIN tags g ON g.id = tt.tag_id
                     WHERE tt.todo_id = t.id) AS tags
             FROM todos t LEFT JOIN places p ON p.id = t.place_id
                 LEFT JOIN kinds k ON k.id = t.kind_id
                 LEFT JOIN todos pt ON pt.id = t.parent_id
                 LEFT JOIN places pp ON pp.id = pt.place_id
                 LEFT JOIN kinds pk ON pk.id = pt.kind_id ",
            $($rest)*
        )
    };
}

// Whether the todo aliased `$t` is a repeating todo's history: a done copy
// with a newer copy in its series (copies' ids grow). The one definition,
// for every query that leaves history out.
macro_rules! is_history {
    ($t:literal) => {
        concat!(
            "(",
            $t,
            ".done AND ",
            $t,
            ".series_id IS NOT NULL AND EXISTS (SELECT 1 FROM todos n
              WHERE n.series_id = ",
            $t,
            ".series_id AND n.id > ",
            $t,
            ".id))"
        )
    };
}

pub(crate) use is_history;

// What's current: not history, nor a sub-task of history. (For
// `select_todos!`, whose todo is `t` and parent `pt`.)
macro_rules! current {
    () => {
        concat!(
            "NOT ",
            is_history!("t"),
            " AND NOT (pt.id IS NOT NULL AND ",
            is_history!("pt"),
            ")"
        )
    };
}

// Renumber one set of siblings (the list's todos, or one todo's
// sub-tasks): the ids given first, in that order, then any the page didn't
// know of (added elsewhere since), in their current order. Unknown and
// repeated ids, and ids from another set, are ignored.
pub(super) async fn set_order(
    pool: &SqlitePool,
    parent: Option<i64>,
    ids: &[i64],
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM todos WHERE parent_id IS ? ORDER BY position, id")
            .bind(parent)
            .fetch_all(&mut *tx)
            .await?;
    let known: HashSet<i64> = current.iter().copied().collect();
    let mut placed = HashSet::new();
    let given = ids
        .iter()
        .copied()
        .filter(|id| known.contains(id) && placed.insert(*id));
    let order: Vec<i64> = given.collect();
    let rest = current.into_iter().filter(|id| !placed.contains(id));
    for (position, id) in (1_i64..).zip(order.into_iter().chain(rest)) {
        sqlx::query("UPDATE todos SET position = ? WHERE id = ?")
            .bind(position)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

// The list's writes, shared by the web handlers and the terminal.

// Add to the end of the list, due when given.
#[cfg(test)]
pub async fn insert(pool: &SqlitePool, title: &str, due: Option<Date>) -> Result<i64, sqlx::Error> {
    insert_tagged(pool, title, due, &[]).await
}

// Add to the end of the list with these tags, together.
pub async fn insert_tagged(
    pool: &SqlitePool,
    title: &str,
    due: Option<Date>,
    tags: &[String],
) -> Result<i64, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO todos (title, due, position)
         VALUES (?, ?, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)) RETURNING id",
    )
    .bind(title)
    .bind(due.map(|due| due.to_string()))
    .fetch_one(&mut *tx)
    .await?;
    crate::tags::add(&mut tx, id, tags).await?;
    tx.commit().await?;
    Ok(id)
}

// Add a sub-task to the end of a parent's; None if the parent is gone or is
// itself a sub-task (one level only).
#[cfg(test)]
pub async fn insert_subtask(
    pool: &SqlitePool,
    parent: i64,
    title: &str,
) -> Result<Option<i64>, sqlx::Error> {
    insert_subtask_tagged(pool, parent, title, &[]).await
}

// A sub-task with these tags, together; None if there's no such todo to
// add to.
pub async fn insert_subtask_tagged(
    pool: &SqlitePool,
    parent: i64,
    title: &str,
    tags: &[String],
) -> Result<Option<i64>, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let id: Option<i64> = sqlx::query_scalar(
        "INSERT INTO todos (title, parent_id, position)
         SELECT ?, id, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)
         FROM todos WHERE id = ? AND parent_id IS NULL RETURNING id",
    )
    .bind(title)
    .bind(parent)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        crate::tags::add(&mut tx, id, tags).await?;
    }
    tx.commit().await?;
    Ok(id)
}

// A todo's sub-tasks, in order.
pub async fn subtasks(pool: &SqlitePool, parent: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE t.parent_id = ? ORDER BY t.position, t.id"
    ))
    .bind(parent)
    .fetch_all(pool)
    .await
}

// A write refused because a place it names doesn't exist (deleted since).
pub fn is_foreign_key_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .is_some_and(sqlx::error::DatabaseError::is_foreign_key_violation)
}

// One todo, if it exists.
pub async fn find(pool: &SqlitePool, id: i64) -> Result<Option<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!("WHERE t.id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
}

// A todo's title and due date; false if it's gone.
pub async fn update(
    pool: &SqlitePool,
    id: i64,
    title: &str,
    due: Option<Date>,
    at: Where,
    repeat: Option<Repeat>,
    tags: &[String],
) -> Result<bool, sqlx::Error> {
    let (place, kind) = match at {
        Where::Nowhere => (None, None),
        Where::Place(place) => (Some(place), None),
        Where::Kind(kind) => (None, Some(kind)),
    };
    // The todo and its tags together.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let saved = sqlx::query(
        "UPDATE todos SET title = ?, due = ?, place_id = ?, kind_id = ?,
             repeat_every = ?, repeat_unit = ?, repeat_from = ? WHERE id = ?",
    )
    .bind(title)
    .bind(due.map(|due| due.to_string()))
    .bind(place)
    .bind(kind)
    .bind(repeat.map(|r| r.every))
    .bind(repeat.map(|r| r.unit.column()))
    .bind(repeat.map(|r| r.from.column()))
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(false);
    }
    crate::tags::set(&mut tx, id, tags).await?;
    tx.commit().await?;
    Ok(true)
}

// Just its due date (the terminal's `w`), so it can't undo a title edited
// meanwhile; false if it's gone.
pub async fn set_due(pool: &SqlitePool, id: i64, due: Option<Date>) -> Result<bool, sqlx::Error> {
    sqlx::query("UPDATE todos SET due = ? WHERE id = ?")
        .bind(due.map(|due| due.to_string()))
        .bind(id)
        .execute(pool)
        .await
        .map(|done| done.rows_affected() > 0)
}

// Ticked or not; None if it's gone.
// (Read back rather than RETURNING, which can't join the place's name.)
// Ticking a repeating one makes its next copy, in the same transaction.
pub async fn set_done(pool: &SqlitePool, id: i64, done: bool) -> Result<Option<Todo>, sqlx::Error> {
    let today = dates::today();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        // History stays done: unticking it would open a second copy.
        concat!(
            "UPDATE todos AS t SET done = ?1, done_on = CASE WHEN ?1 THEN COALESCE(done_on, ?2) END
             WHERE t.id = ?3 AND NOT ",
            is_history!("t")
        ),
    )
    .bind(done)
    .bind(today.to_string())
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if done {
        roll(&mut tx, id, today).await?;
    }
    tx.commit().await?;
    find(pool, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let today = dates::today();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // The right-hand sides read the row as it was.
    let now: Option<bool> = sqlx::query_scalar(
        // History stays done (nothing to toggle).
        concat!(
            "UPDATE todos AS t SET done = NOT done, done_on = CASE WHEN done THEN NULL ELSE ? END
             WHERE t.id = ? AND NOT ",
            is_history!("t"),
            " RETURNING done"
        ),
    )
    .bind(today.to_string())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if now == Some(true) {
        roll(&mut tx, id, today).await?;
    }
    tx.commit().await?;
    Ok(now.is_some())
}

// A repeating todo just ticked: its next copy (same title, place or kind,
// rule and series, at the next date), with its sub-tasks again, unticked.
// Not for a sub-task, nor if the series already has an open copy (a second
// tick of the same one).
async fn roll(tx: &mut SqliteConnection, id: i64, today: Date) -> Result<(), sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Ticked {
        title: String,
        due: Option<String>,
        place_id: Option<i64>,
        kind_id: Option<i64>,
        parent_id: Option<i64>,
        position: i64,
        repeat_every: Option<i64>,
        repeat_unit: Option<String>,
        repeat_from: Option<String>,
        series_id: Option<i64>,
    }
    let ticked: Option<Ticked> = sqlx::query_as(
        "SELECT title, due, place_id, kind_id, parent_id, position,
                repeat_every, repeat_unit, repeat_from, series_id
         FROM todos WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(ticked) = ticked.filter(|t| t.parent_id.is_none()) else {
        return Ok(());
    };
    let rule = Repeat::from_columns(
        ticked.repeat_every,
        ticked.repeat_unit.as_deref(),
        ticked.repeat_from.as_deref(),
    );
    let Some(rule) = rule else {
        return Ok(());
    };
    let series = ticked.series_id.unwrap_or(id);
    let open: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM todos WHERE series_id = ? AND id != ? AND NOT done LIMIT 1",
    )
    .bind(series)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    if open.is_some() {
        return Ok(());
    }
    // Months keep the series' day: its first copy's, else this one's.
    let first: Option<Option<String>> = sqlx::query_scalar("SELECT due FROM todos WHERE id = ?")
        .bind(series)
        .fetch_optional(&mut *tx)
        .await?;
    let due = ticked.due.as_deref().and_then(dates::parse);
    let first = first.flatten().as_deref().and_then(dates::parse);
    let day = crate::todos::repeat::series_day(due, first, today);
    let Some(next) = rule.next(due, day, today) else {
        return Ok(());
    };
    sqlx::query("UPDATE todos SET series_id = ? WHERE id = ?")
        .bind(series)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let copy: i64 = sqlx::query_scalar(
        "INSERT INTO todos (title, due, place_id, kind_id, position,
                            repeat_every, repeat_unit, repeat_from, series_id)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&ticked.title)
    .bind(next.to_string())
    .bind(ticked.place_id)
    .bind(ticked.kind_id)
    .bind(ticked.position)
    .bind(rule.every)
    .bind(rule.unit.column())
    .bind(rule.from.column())
    .bind(series)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO todos (title, place_id, kind_id, parent_id, position)
         SELECT title, place_id, kind_id, ?, position FROM todos WHERE parent_id = ?",
    )
    .bind(copy)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    // Its tags too (its sub-tasks', ponytail: not yet).
    sqlx::query(
        "INSERT INTO todo_tags (todo_id, tag_id) SELECT ?, tag_id FROM todo_tags WHERE todo_id = ?",
    )
    .bind(copy)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

// A repeating todo's open copy (its next, once it's ticked).
pub(super) async fn next_copy(pool: &SqlitePool, id: i64) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT n.id FROM todos t JOIN todos n ON n.series_id = t.series_id
         WHERE t.id = ? AND NOT n.done ORDER BY n.id DESC LIMIT 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
}

// A series' done copies, the latest first: when each was done (or due).
pub async fn history(pool: &SqlitePool, series: i64) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(done_on, due, '') FROM todos
         WHERE (series_id = ?1 OR id = ?1) AND done ORDER BY id DESC LIMIT 12",
    )
    .bind(series)
    .fetch_all(pool)
    .await
}

pub async fn remove(pool: &SqlitePool, id: i64) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM todos WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .map(|_| ())
}

// Swap positions with the todo just above or below (among its siblings), in
// one transaction, and say whether it moved: at either end (or for a todo
// that's gone) it doesn't. IMMEDIATE takes the write lock up front: a deferred transaction
// that reads, then writes, can fail with "busy" when another write overlaps.
pub async fn swap_with_neighbour(
    pool: &SqlitePool,
    id: i64,
    direction: Direction,
) -> Result<bool, sqlx::Error> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let found = sqlx::query_as::<_, (i64, Option<i64>)>(
        "SELECT position, parent_id FROM todos WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((position, parent)) = found else {
        return Ok(false);
    };
    // Among its siblings: the list's todos, or one parent's sub-tasks.
    let neighbour = match direction {
        Direction::Up => {
            concat!(
                "SELECT t.id, t.position FROM todos t WHERE t.position < ? AND t.parent_id IS ?
                 AND NOT ",
                is_history!("t"),
                " ORDER BY t.position DESC, t.id DESC LIMIT 1"
            )
        }
        Direction::Down => {
            concat!(
                "SELECT t.id, t.position FROM todos t WHERE t.position > ? AND t.parent_id IS ?
                 AND NOT ",
                is_history!("t"),
                " ORDER BY t.position ASC, t.id ASC LIMIT 1"
            )
        }
    };
    let Some((other, other_position)) = sqlx::query_as::<_, (i64, i64)>(neighbour)
        .bind(position)
        .bind(parent)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(false);
    };
    for (todo, to) in [(id, other_position), (other, position)] {
        sqlx::query("UPDATE todos SET position = ? WHERE id = ?")
            .bind(to)
            .bind(todo)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(true)
}

// The todos due from `first` to `last` (inclusive), in due order, sub-tasks
// by their own date or their parent's. Dates are stored zero-padded ISO, so
// text order is date order.
pub async fn due_between(
    pool: &SqlitePool,
    first: Date,
    last: Date,
) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        // History shows (when it was due), but not its sub-tasks.
        "WHERE COALESCE(t.due, pt.due) BETWEEN ? AND ? AND NOT (pt.id IS NOT NULL AND ",
        is_history!("pt"),
        ") ORDER BY effective_due, COALESCE(pt.position, t.position), t.parent_id IS NOT NULL,
             t.position, t.id"
    ))
    .bind(first.to_string())
    .bind(last.to_string())
    .fetch_all(pool)
    .await
}

// Titles to suggest as one's typed (`<datalist>`): every title kept (done
// or not; a deleted todo's goes with it), once each ignoring case, spelled
// as its most recently added todo spells it (an older one edited since
// doesn't count), the most recently added first.
// ponytail: the latest 100, by a scan and group-by on every list read and
// row action; an index on `title COLLATE NOCASE` if that ever shows.
// Ranking by how often (for staples), and picking one copying its place
// and sub-tasks (templates), later.
pub async fn suggestions(pool: &SqlitePool) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT title FROM todos
         WHERE id IN (SELECT MAX(id) FROM todos GROUP BY title COLLATE NOCASE)
         ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(pool)
    .await
}

// Everything that can be done at a place, in list order: todos at it, at a
// kind it is, and sub-tasks taking either from their todo (done ones too;
// the place's page sinks them).
pub async fn at_place(pool: &SqlitePool, place: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (?1 = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.place_id
                ELSE t.place_id END
            OR CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL THEN pt.kind_id
                ELSE t.kind_id END IN (SELECT kind_id FROM place_kinds WHERE place_id = ?1))
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(place)
    .fetch_all(pool)
    .await
}

// A tag's todos, current, in list order: those with it, and sub-tasks of
// those (which have their todo's tags too).
pub async fn tagged(pool: &SqlitePool, tag: i64) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (EXISTS (SELECT 1 FROM todo_tags WHERE todo_id = t.id AND tag_id = ?1)
            OR EXISTS (SELECT 1 FROM todo_tags WHERE todo_id = pt.id AND tag_id = ?1))
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(tag)
    .fetch_all(pool)
    .await
}

// A saved view's todos, current, in list order: with any of its tags (or
// their todo's), or every todo if it has none; due as its filter says (by
// their own date or their todo's: today or before, by `week_end`, or
// undated); done ones too unless it hides them (and, by date, only those
// done today).
pub async fn in_view(
    pool: &SqlitePool,
    view: i64,
    due: &str,
    done: &str,
    today: Date,
    week_end: Date,
) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE (NOT EXISTS (SELECT 1 FROM view_tags WHERE view_id = ?1)
            OR EXISTS (SELECT 1 FROM todo_tags tt JOIN view_tags vt ON vt.tag_id = tt.tag_id
                       WHERE vt.view_id = ?1 AND tt.todo_id IN (t.id, pt.id)))
         AND CASE ?2
             WHEN 'soon' THEN COALESCE(t.due, pt.due) <= ?3
             WHEN 'week' THEN COALESCE(t.due, pt.due) <= ?4
             WHEN 'undated' THEN COALESCE(t.due, pt.due) IS NULL
             ELSE 1 END
         AND (?5 = 'sink' OR NOT t.done)
         -- By date, done ones only if done today: today's progress, not
         -- every dated todo ever ticked.
         AND (?2 NOT IN ('soon', 'week') OR NOT t.done OR t.done_on = ?3)
         AND ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .bind(view)
    .bind(due)
    .bind(today.to_string())
    .bind(week_end.to_string())
    .bind(done)
    .fetch_all(pool)
    .await
}

// Every todo, sub-tasks included, in list order: each todo, then its
// sub-tasks. (Positions rank siblings, so a sub-task sorts by its parent's
// first, then its own.)
pub async fn todos(pool: &SqlitePool) -> Result<Vec<Todo>, sqlx::Error> {
    sqlx::query_as(select_todos!(
        "WHERE ",
        current!(),
        " ORDER BY COALESCE(pt.position, t.position), t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .fetch_all(pool)
    .await
}

// Whether this todo exists and isn't a repeating todo's history.
pub async fn is_current(pool: &SqlitePool, id: i64) -> Result<bool, sqlx::Error> {
    let found: Option<i64> = sqlx::query_scalar(concat!(
        "SELECT id FROM todos t WHERE t.id = ? AND NOT ",
        is_history!("t")
    ))
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}
