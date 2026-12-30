// Todos in the database: every query and write (none in handlers), in SQL
// checked against the schema at compile time (`query!`). Reads go through
// the `todo_rows` view (the migration), which joins a todo's place, kind
// and parent and says what's shared: its effective date, place and kind,
// whether it's history (`is_history`, one definition) or `current`, and
// its `list_position`. `select_todos!` reads `Todo`s from it.
use std::collections::HashSet;

use sqlx::PgConnection;
use time::Date;

use super::model::{Direction, Todo, Where};
use crate::dates;
use crate::db::{self, Error, Pool};
use crate::todos::repeat::Repeat;

// `Todo`s from `todo_rows`, the rest of the statement (a literal: WHERE,
// ORDER BY) and its arguments given. The list's order is
// `ORDER BY list_position, parent_id IS NOT NULL, position, id`.
macro_rules! select_todos {
    ($rest:tt $(, $arg:expr)* $(,)?) => {
        sqlx::query_as!(
            Todo,
            r#"SELECT id AS "id!", title AS "title!", done AS "done!", due AS "due?",
                   place_id AS "place_id?", place AS "place?", kind_id AS "kind_id?",
                   kind AS "kind?", parent_id AS "parent_id?", parent AS "parent?",
                   effective_due AS "effective_due?", effective_place_id AS "effective_place_id?",
                   parent_place AS "parent_place?", parent_kind AS "parent_kind?",
                   repeat_every AS "repeat_every?", repeat_unit AS "repeat_unit?",
                   repeat_from AS "repeat_from?", series_id AS "series_id?", tags AS "tags?"
               FROM todo_rows "# + $rest
            $(, $arg)*
        )
    };
}

// Renumber one set of siblings (the list's todos, or one todo's
// sub-tasks): the ids given first, in that order, then any the page didn't
// know of (added elsewhere since), in their current order. Unknown and
// repeated ids, and ids from another set, are ignored.
pub(super) async fn set_order(pool: &Pool, parent: Option<i64>, ids: &[i64]) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let current = sqlx::query_scalar!(
        "SELECT id FROM todos WHERE parent_id IS NOT DISTINCT FROM $1 ORDER BY position, id",
        parent
    )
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
        sqlx::query!("UPDATE todos SET position = $1 WHERE id = $2", position, id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await
}

// The list's writes, shared by the web handlers and the terminal.

// Add to the end of the list, due when given.
#[cfg(test)]
pub async fn insert(pool: &Pool, title: &str, due: Option<Date>) -> Result<i64, Error> {
    insert_tagged(pool, title, due, &[]).await
}

// Add to the end of the list with these tags, together. Under the write
// lock, so two adds can't take the same position (a tie would stop ↑/↓,
// which compare positions).
pub async fn insert_tagged(
    pool: &Pool,
    title: &str,
    due: Option<Date>,
    tags: &[String],
) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO todos (title, due, position)
         VALUES ($1, $2, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)) RETURNING id",
        title,
        due
    )
    .fetch_one(&mut *tx)
    .await?;
    crate::tags::add(&mut tx, id, tags).await?;
    tx.commit().await?;
    Ok(id)
}

// Add a sub-task to the end of a parent's; None if the parent is gone or is
// itself a sub-task (one level only).
#[cfg(test)]
pub async fn insert_subtask(pool: &Pool, parent: i64, title: &str) -> Result<Option<i64>, Error> {
    insert_subtask_tagged(pool, parent, title, &[]).await
}

// A sub-task with these tags, together; None if there's no such todo to
// add to.
pub async fn insert_subtask_tagged(
    pool: &Pool,
    parent: i64,
    title: &str,
    tags: &[String],
) -> Result<Option<i64>, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO todos (title, parent_id, position)
         SELECT $1, id, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos)
         FROM todos WHERE id = $2 AND parent_id IS NULL RETURNING id",
        title,
        parent
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        crate::tags::add(&mut tx, id, tags).await?;
    }
    tx.commit().await?;
    Ok(id)
}

// A todo's sub-tasks, in order.
pub async fn subtasks(pool: &Pool, parent: i64) -> Result<Vec<Todo>, Error> {
    select_todos!("WHERE parent_id = $1 ORDER BY position, id", parent)
        .fetch_all(pool)
        .await
}

// One todo, if it exists.
pub async fn find(pool: &Pool, id: i64) -> Result<Option<Todo>, Error> {
    select_todos!("WHERE id = $1", id)
        .fetch_optional(pool)
        .await
}

// A todo's title, due date, place or kind, rule and tags; false if it's
// gone.
pub async fn update(
    pool: &Pool,
    id: i64,
    title: &str,
    due: Option<Date>,
    at: Where,
    repeat: Option<Repeat>,
    tags: &[String],
) -> Result<bool, Error> {
    let (place, kind) = match at {
        Where::Nowhere => (None, None),
        Where::Place(place) => (Some(place), None),
        Where::Kind(kind) => (None, Some(kind)),
    };
    // The todo and its tags together.
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!(
        "UPDATE todos SET title = $1, due = $2, place_id = $3, kind_id = $4,
             repeat_every = $5, repeat_unit = $6, repeat_from = $7 WHERE id = $8",
        title,
        due,
        place,
        kind,
        repeat.map(|r| r.every),
        repeat.map(|r| r.unit.column()),
        repeat.map(|r| r.from.column()),
        id
    )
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
pub async fn set_due(pool: &Pool, id: i64, due: Option<Date>) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let saved = sqlx::query!("UPDATE todos SET due = $1 WHERE id = $2", due, id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(saved.rows_affected() > 0)
}

// Ticked or not; None if it's gone. Ticking a repeating one makes its next
// copy, in the same transaction.
pub async fn set_done(pool: &Pool, id: i64, done: bool) -> Result<Option<Todo>, Error> {
    let today = dates::today();
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    // History stays done: unticking it would open a second copy.
    sqlx::query!(
        "UPDATE todos AS t SET done = $1, done_on = CASE WHEN $1 THEN COALESCE(done_on, $2) END
         WHERE t.id = $3 AND NOT is_history(t)",
        done,
        today,
        id
    )
    .execute(&mut *tx)
    .await?;
    if done {
        roll(&mut tx, id, today).await?;
    }
    tx.commit().await?;
    find(pool, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &Pool, id: i64) -> Result<bool, Error> {
    let today = dates::today();
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    // The right-hand sides read the row as it was. History stays done
    // (nothing to toggle).
    let now = sqlx::query_scalar!(
        "UPDATE todos AS t SET done = NOT done, done_on = CASE WHEN done THEN NULL ELSE $1::date END
         WHERE t.id = $2 AND NOT is_history(t) RETURNING done",
        today,
        id
    )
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
async fn roll(conn: &mut PgConnection, id: i64, today: Date) -> Result<(), Error> {
    let ticked = sqlx::query!(
        "SELECT title, due, place_id, kind_id, parent_id, position,
                repeat_every, repeat_unit, repeat_from, series_id
         FROM todos WHERE id = $1",
        id
    )
    .fetch_optional(&mut *conn)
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
    let open = sqlx::query_scalar!(
        "SELECT id FROM todos WHERE series_id = $1 AND id <> $2 AND NOT done LIMIT 1",
        series,
        id
    )
    .fetch_optional(&mut *conn)
    .await?;
    if open.is_some() {
        return Ok(());
    }
    // Months keep the series' day: its first copy's, else this one's.
    let first = sqlx::query_scalar!("SELECT due FROM todos WHERE id = $1", series)
        .fetch_optional(&mut *conn)
        .await?;
    let day = crate::todos::repeat::series_day(ticked.due, first.flatten(), today);
    let Some(next) = rule.next(ticked.due, day, today) else {
        return Ok(());
    };
    sqlx::query!("UPDATE todos SET series_id = $1 WHERE id = $2", series, id)
        .execute(&mut *conn)
        .await?;
    let copy = sqlx::query_scalar!(
        "INSERT INTO todos (title, due, place_id, kind_id, position,
                            repeat_every, repeat_unit, repeat_from, series_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING id",
        ticked.title,
        next,
        ticked.place_id,
        ticked.kind_id,
        ticked.position,
        rule.every,
        rule.unit.column(),
        rule.from.column(),
        series
    )
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query!(
        "INSERT INTO todos (title, place_id, kind_id, parent_id, position)
         SELECT title, place_id, kind_id, $1, position FROM todos WHERE parent_id = $2",
        copy,
        id
    )
    .execute(&mut *conn)
    .await?;
    // Its tags too (its sub-tasks', ponytail: not yet).
    sqlx::query!(
        "INSERT INTO todo_tags (todo_id, tag_id) SELECT $1, tag_id FROM todo_tags WHERE todo_id = $2",
        copy,
        id
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// A repeating todo's open copy (its next, once it's ticked).
pub(super) async fn next_copy(pool: &Pool, id: i64) -> Result<Option<i64>, Error> {
    sqlx::query_scalar!(
        "SELECT n.id FROM todos t JOIN todos n ON n.series_id = t.series_id
         WHERE t.id = $1 AND NOT n.done ORDER BY n.id DESC LIMIT 1",
        id
    )
    .fetch_optional(pool)
    .await
}

// A series' done copies, the latest first: when each was done (or due).
pub async fn history(pool: &Pool, series: i64) -> Result<Vec<Option<Date>>, Error> {
    sqlx::query_scalar!(
        "SELECT COALESCE(done_on, due) FROM todos
         WHERE (series_id = $1 OR id = $1) AND done ORDER BY id DESC LIMIT 12",
        series
    )
    .fetch_all(pool)
    .await
}

pub async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    sqlx::query!("DELETE FROM todos WHERE id = $1", id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

// Swap positions with the todo just above or below (among its siblings), in
// one transaction, and say whether it moved: at either end (or for a todo
// that's gone) it doesn't.
pub async fn swap_with_neighbour(
    pool: &Pool,
    id: i64,
    direction: Direction,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx).await?;
    let found = sqlx::query!("SELECT position, parent_id FROM todos WHERE id = $1", id)
        .fetch_optional(&mut *tx)
        .await?;
    let Some(found) = found else {
        return Ok(false);
    };
    // Among its siblings: the list's todos, or one parent's sub-tasks.
    let neighbour = match direction {
        Direction::Up => sqlx::query!(
            "SELECT t.id, t.position FROM todos t
                 WHERE t.position < $1 AND t.parent_id IS NOT DISTINCT FROM $2 AND NOT is_history(t)
                 ORDER BY t.position DESC, t.id DESC LIMIT 1",
            found.position,
            found.parent_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.id, row.position)),
        Direction::Down => sqlx::query!(
            "SELECT t.id, t.position FROM todos t
                 WHERE t.position > $1 AND t.parent_id IS NOT DISTINCT FROM $2 AND NOT is_history(t)
                 ORDER BY t.position, t.id LIMIT 1",
            found.position,
            found.parent_id
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.id, row.position)),
    };
    let Some((other, other_position)) = neighbour else {
        return Ok(false);
    };
    for (todo, to) in [(id, other_position), (other, found.position)] {
        sqlx::query!("UPDATE todos SET position = $1 WHERE id = $2", to, todo)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(true)
}

// The todos due from `first` to `last` (inclusive), in due order, sub-tasks
// by their own date or their parent's. History shows (when it was due), but
// not its sub-tasks.
pub async fn due_between(pool: &Pool, first: Date, last: Date) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "WHERE effective_due BETWEEN $1 AND $2 AND NOT under_history
         ORDER BY effective_due, list_position, parent_id IS NOT NULL, position, id",
        first,
        last
    )
    .fetch_all(pool)
    .await
}

// Titles to suggest as one's typed (`<datalist>`): every title kept (done
// or not; a deleted todo's goes with it), once each ignoring case, spelled
// as its most recently added todo spells it (an older one edited since
// doesn't count), the most recently added first.
// ponytail: the latest 100, by a scan and group-by on every list read and
// row action; an index on `lower(title)` if that ever shows.
// Ranking by how often (for staples), and picking one copying its place
// and sub-tasks (templates), later.
pub async fn suggestions(pool: &Pool) -> Result<Vec<String>, Error> {
    sqlx::query_scalar!(
        "SELECT title FROM todos
         WHERE id IN (SELECT MAX(id) FROM todos GROUP BY lower(title))
         ORDER BY id DESC LIMIT 100"
    )
    .fetch_all(pool)
    .await
}

// Everything that can be done at a place, in list order: todos at it, at a
// kind it is, and sub-tasks taking either from their todo (done ones too;
// the place's page sinks them).
pub async fn at_place(pool: &Pool, place: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "WHERE (effective_place_id = $1
            OR effective_kind_id IN (SELECT kind_id FROM place_kinds WHERE place_id = $1))
         AND current
         ORDER BY list_position, parent_id IS NOT NULL, position, id",
        place
    )
    .fetch_all(pool)
    .await
}

// A tag's todos, current, in list order: those with it, and sub-tasks of
// those (which have their todo's tags too).
pub async fn tagged(pool: &Pool, tag: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "WHERE EXISTS (SELECT 1 FROM todo_tags
                       WHERE todo_id IN (todo_rows.id, todo_rows.parent_id) AND tag_id = $1)
         AND current
         ORDER BY list_position, parent_id IS NOT NULL, position, id",
        tag
    )
    .fetch_all(pool)
    .await
}

// A saved view's todos, current, in list order: with any of its tags (or
// their todo's), or every todo if it has none; due as its filter says (by
// their own date or their todo's: today or before, by `week_end`, or
// undated); done ones too unless it hides them (and, by date, only those
// done today, its progress, not every dated todo ever ticked).
// Its filters are fixed SQL with the view's settings as arguments, so the
// one query is checked at compile time like the rest.
pub async fn in_view(
    pool: &Pool,
    view: i64,
    due: &str,
    done: &str,
    today: Date,
    week_end: Date,
) -> Result<Vec<Todo>, Error> {
    // Due on or before this, by the view's dates; None for any date.
    let by = match due {
        "soon" => Some(today),
        "week" => Some(week_end),
        _ => None,
    };
    select_todos!(
        "WHERE (NOT EXISTS (SELECT 1 FROM view_tags WHERE view_id = $1)
            OR EXISTS (SELECT 1 FROM todo_tags tt JOIN view_tags vt ON vt.tag_id = tt.tag_id
                       WHERE vt.view_id = $1 AND tt.todo_id IN (todo_rows.id, todo_rows.parent_id)))
         AND ($2::date IS NULL OR (effective_due <= $2 AND (NOT done OR done_on = $3)))
         AND ($4 <> 'undated' OR effective_due IS NULL)
         AND ($5 <> 'hide' OR NOT done)
         AND current
         ORDER BY list_position, parent_id IS NOT NULL, position, id",
        view,
        by,
        today,
        due,
        done
    )
    .fetch_all(pool)
    .await
}

// Every todo, sub-tasks included, in list order.
pub async fn todos(pool: &Pool) -> Result<Vec<Todo>, Error> {
    select_todos!("WHERE current ORDER BY list_position, parent_id IS NOT NULL, position, id")
        .fetch_all(pool)
        .await
}

// Whether this todo exists and isn't a repeating todo's history.
pub async fn is_current(pool: &Pool, id: i64) -> Result<bool, Error> {
    let found = sqlx::query_scalar!(
        "SELECT t.id FROM todos t WHERE t.id = $1 AND NOT is_history(t)",
        id
    )
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}
