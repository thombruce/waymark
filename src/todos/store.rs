// Todos in the database: every query and write (none in handlers), in SQL
// checked against the schema at compile time (`query!`). Reads go through
// `todo_rows(user_id)` (the migration), a function walking the account's
// trees, which joins a todo's place, kind and parent and says what's
// shared: its effective date, place, kind and event (the nearest
// ancestor's), whether it's history (`is_history`, one definition, its
// own or an ancestor's) or `current`, its `lineage` and its `list_path`.
// `select_todos!` reads `Todo`s from it.
//
// Every function takes the account (`Owner`) and touches only its todos:
// each query filters by `user_id`, and the foreign keys keep a todo's
// place, kind, parent and tags its own account's.
use std::collections::HashSet;

use sqlx::PgConnection;
use time::Date;

use super::model::{Direction, Todo, Where};
use crate::accounts::Owner;
use crate::dates;
use crate::db::{self, Error, Pool};
use crate::todos::repeat::Repeat;

// `Todo`s from `todo_rows`, the rest of the statement given (a literal:
// `todo_rows($1)` with the account's parameter, then WHERE and ORDER BY)
// and its arguments. The list's order is `ORDER BY list_path` (depth
// first: each todo after its parent, siblings by position).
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
                   repeat_from AS "repeat_from?", series_id AS "series_id?", tags AS "tags?",
                   stage AS "stage!", done_on AS "done_on?", event_id AS "event_id?", event AS "event?",
                   parent_event AS "parent_event?", depth AS "depth!"
               FROM "# + $rest
            $(, $arg)*
        )
    };
}

// Renumber one set of siblings (the list's todos, or one todo's
// sub-tasks): the ids given first, in that order, then any the page didn't
// know of (added elsewhere since), in their current order. Unknown and
// repeated ids, and ids from another set (or account), are ignored.
pub(super) async fn set_order(
    pool: &Pool,
    owner: Owner,
    parent: Option<i64>,
    ids: &[i64],
) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let current = sqlx::query_scalar!(
        "SELECT id FROM todos WHERE user_id = $1 AND parent_id IS NOT DISTINCT FROM $2
         ORDER BY position, id",
        owner.id(),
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
        sqlx::query!(
            "UPDATE todos SET position = $1 WHERE id = $2 AND user_id = $3",
            position,
            id,
            owner.id()
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

// The list's writes, shared by the web handlers and the terminal.

// Add to the end of the list, due when given.
#[cfg(test)]
pub async fn insert(
    pool: &Pool,
    owner: Owner,
    title: &str,
    due: Option<Date>,
) -> Result<i64, Error> {
    insert_tagged(pool, owner, title, due, &[]).await
}

// Add to the end of the list with these tags, together. Under the write
// lock, so two adds can't take the same position (a tie would stop ↑/↓,
// which compare positions).
pub async fn insert_tagged(
    pool: &Pool,
    owner: Owner,
    title: &str,
    due: Option<Date>,
    tags: &[String],
) -> Result<i64, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO todos (user_id, title, due, position)
         VALUES ($1, $2, $3, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos WHERE user_id = $1))
         RETURNING id",
        owner.id(),
        title,
        due
    )
    .fetch_one(&mut *tx)
    .await?;
    crate::tags::add(&mut tx, owner, id, tags).await?;
    tx.commit().await?;
    Ok(id)
}

// Add a sub-task to the end of a parent's; None if the parent is gone,
// another account's, history (or under it), or already at the deepest
// level (`MAX_DEPTH`).
#[cfg(test)]
pub async fn insert_subtask(
    pool: &Pool,
    owner: Owner,
    parent: i64,
    title: &str,
) -> Result<Option<i64>, Error> {
    insert_subtask_tagged(pool, owner, parent, title, &[]).await
}

// A sub-task with these tags, together; None if there's no such todo to
// add to.
pub async fn insert_subtask_tagged(
    pool: &Pool,
    owner: Owner,
    parent: i64,
    title: &str,
    tags: &[String],
) -> Result<Option<i64>, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let id = sqlx::query_scalar!(
        "INSERT INTO todos (user_id, title, parent_id, position)
         SELECT $1, $2, r.id, (SELECT COALESCE(MAX(position), 0) + 1 FROM todos WHERE user_id = $1)
         FROM todo_rows($1) r WHERE r.id = $3 AND r.current AND r.depth < $4 - 1 RETURNING id",
        owner.id(),
        title,
        parent,
        super::model::MAX_DEPTH
    )
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = id {
        crate::tags::add(&mut tx, owner, id, tags).await?;
    }
    tx.commit().await?;
    Ok(id)
}

// A todo's sub-tasks, in order.
pub async fn subtasks(pool: &Pool, owner: Owner, parent: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE parent_id = $2 ORDER BY position, id",
        owner.id(),
        parent
    )
    .fetch_all(pool)
    .await
}

// One todo, if it exists (and is this account's).
pub async fn find(pool: &Pool, owner: Owner, id: i64) -> Result<Option<Todo>, Error> {
    select_todos!("todo_rows($1) WHERE id = $2", owner.id(), id)
        .fetch_optional(pool)
        .await
}

// A todo's title, due date, place or kind, rule, tags and event; false if
// it's gone. A place, kind or event of another account's is a foreign key
// violation, as a gone one is.
#[allow(clippy::too_many_arguments)]
pub async fn update(
    pool: &Pool,
    owner: Owner,
    id: i64,
    title: &str,
    due: Option<Date>,
    at: Where,
    repeat: Option<Repeat>,
    tags: &[String],
    event: Option<i64>,
) -> Result<bool, Error> {
    let (place, kind) = match at {
        Where::Nowhere => (None, None),
        Where::Place(place) => (Some(place), None),
        Where::Kind(kind) => (None, Some(kind)),
    };
    // The todo and its tags together.
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let saved = sqlx::query!(
        "UPDATE todos SET title = $1, due = $2, place_id = $3, kind_id = $4,
             repeat_every = $5, repeat_unit = $6, repeat_from = $7, event_id = $10
         WHERE id = $8 AND user_id = $9",
        title,
        due,
        place,
        kind,
        repeat.map(|r| r.every),
        repeat.map(|r| r.unit.column()),
        repeat.map(|r| r.from.column()),
        id,
        owner.id(),
        event
    )
    .execute(&mut *tx)
    .await?;
    if saved.rows_affected() == 0 {
        return Ok(false);
    }
    crate::tags::set(&mut tx, owner, id, tags).await?;
    tx.commit().await?;
    Ok(true)
}

// Just its due date (the terminal's `w`), so it can't undo a title edited
// meanwhile; false if it's gone.
pub async fn set_due(pool: &Pool, owner: Owner, id: i64, due: Option<Date>) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let saved = sqlx::query!(
        "UPDATE todos SET due = $1 WHERE id = $2 AND user_id = $3",
        due,
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(saved.rows_affected() > 0)
}

// Ticked or not; None if it's gone. Ticking a repeating one makes its next
// copy, in the same transaction.
pub async fn set_done(
    pool: &Pool,
    owner: Owner,
    id: i64,
    done: bool,
) -> Result<Option<Todo>, Error> {
    let today = dates::today();
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    // History stays done: unticking it would open a second copy. And only
    // a todo this ticked rolls: history (left alone here) or one that's gone
    // mustn't make a new copy.
    let ticked = sqlx::query!(
        "UPDATE todos AS t SET done = $1, done_on = CASE WHEN $1 THEN COALESCE(done_on, $2) END
         WHERE t.id = $3 AND t.user_id = $4 AND NOT is_history(t)",
        done,
        today,
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    if done && ticked.rows_affected() > 0 {
        roll(&mut tx, owner, id, today).await?;
    }
    tx.commit().await?;
    find(pool, owner, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &Pool, owner: Owner, id: i64) -> Result<bool, Error> {
    let today = dates::today();
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    // The right-hand sides read the row as it was. History stays done
    // (nothing to toggle).
    let now = sqlx::query_scalar!(
        "UPDATE todos AS t SET done = NOT done, done_on = CASE WHEN done THEN NULL ELSE $1::date END
         WHERE t.id = $2 AND t.user_id = $3 AND NOT is_history(t) RETURNING done",
        today,
        id,
        owner.id()
    )
    .fetch_optional(&mut *tx)
    .await?;
    if now == Some(true) {
        roll(&mut tx, owner, id, today).await?;
    }
    tx.commit().await?;
    Ok(now.is_some())
}

// A repeating todo just ticked (its account's, checked by the caller): its
// next copy (same title, place or kind, rule and series, at the next
// date, for the same event), with its whole subtree of sub-tasks again,
// unticked. Not for a sub-task, nor if the
// series already has an open copy (a second tick of the same one).
async fn roll(conn: &mut PgConnection, owner: Owner, id: i64, today: Date) -> Result<(), Error> {
    let ticked = sqlx::query!(
        "SELECT title, due, place_id, kind_id, parent_id, position,
                repeat_every, repeat_unit, repeat_from, series_id, event_id
         FROM todos WHERE id = $1 AND user_id = $2",
        id,
        owner.id()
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
        "SELECT id FROM todos WHERE series_id = $1 AND id <> $2 AND user_id = $3 AND NOT done
         LIMIT 1",
        series,
        id,
        owner.id()
    )
    .fetch_optional(&mut *conn)
    .await?;
    if open.is_some() {
        return Ok(());
    }
    // Months keep the series' day: its first copy's, else this one's.
    let first = sqlx::query_scalar!(
        "SELECT due FROM todos WHERE id = $1 AND user_id = $2",
        series,
        owner.id()
    )
    .fetch_optional(&mut *conn)
    .await?;
    let day = crate::todos::repeat::series_day(ticked.due, first.flatten(), today);
    let Some(next) = rule.next(ticked.due, day, today) else {
        return Ok(());
    };
    sqlx::query!(
        "UPDATE todos SET series_id = $1 WHERE id = $2 AND user_id = $3",
        series,
        id,
        owner.id()
    )
    .execute(&mut *conn)
    .await?;
    let copy = sqlx::query_scalar!(
        "INSERT INTO todos (user_id, title, due, place_id, kind_id, position,
                            repeat_every, repeat_unit, repeat_from, series_id, event_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
        owner.id(),
        ticked.title,
        next,
        ticked.place_id,
        ticked.kind_id,
        ticked.position,
        rule.every,
        rule.unit.column(),
        rule.from.column(),
        series,
        ticked.event_id
    )
    .fetch_one(&mut *conn)
    .await?;
    copy_subtasks(conn, owner, id, copy).await?;
    // Its tags too (its sub-tasks', ponytail: not yet).
    sqlx::query!(
        "INSERT INTO todo_tags (user_id, todo_id, tag_id)
         SELECT user_id, $1, tag_id FROM todo_tags WHERE todo_id = $2 AND user_id = $3",
        copy,
        id,
        owner.id()
    )
    .execute(&mut *conn)
    .await?;
    Ok(())
}

// `from`'s sub-tasks at every level, again under `to` (a repeating todo's
// next copy), each under its own parent's copy, unticked and undated.
// ponytail: a statement per sub-task; trees are small (`MAX_DEPTH`).
async fn copy_subtasks(
    conn: &mut PgConnection,
    owner: Owner,
    from: i64,
    to: i64,
) -> Result<(), Error> {
    let mut copying = vec![(from, to)];
    while let Some((old, new)) = copying.pop() {
        let subs = sqlx::query!(
            "SELECT id, title, place_id, kind_id, position, event_id FROM todos
             WHERE parent_id = $1 AND user_id = $2 ORDER BY position, id",
            old,
            owner.id()
        )
        .fetch_all(&mut *conn)
        .await?;
        for sub in subs {
            let copied = sqlx::query_scalar!(
                "INSERT INTO todos (user_id, title, place_id, kind_id, parent_id, position, event_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
                owner.id(),
                sub.title,
                sub.place_id,
                sub.kind_id,
                new,
                sub.position,
                sub.event_id
            )
            .fetch_one(&mut *conn)
            .await?;
            copying.push((sub.id, copied));
        }
    }
    Ok(())
}

// A repeating todo's open copy (its next, once it's ticked).
pub(super) async fn next_copy(pool: &Pool, owner: Owner, id: i64) -> Result<Option<i64>, Error> {
    sqlx::query_scalar!(
        "SELECT n.id FROM todos t JOIN todos n ON n.series_id = t.series_id AND n.user_id = t.user_id
         WHERE t.id = $1 AND t.user_id = $2 AND NOT n.done ORDER BY n.id DESC LIMIT 1",
        id,
        owner.id()
    )
    .fetch_optional(pool)
    .await
}

// A series' done copies, the latest first: when each was done (or due).
pub async fn history(pool: &Pool, owner: Owner, series: i64) -> Result<Vec<Option<Date>>, Error> {
    sqlx::query_scalar!(
        "SELECT COALESCE(done_on, due) FROM todos
         WHERE (series_id = $1 OR id = $1) AND user_id = $2 AND done ORDER BY id DESC LIMIT 12",
        series,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

pub async fn remove(pool: &Pool, owner: Owner, id: i64) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    sqlx::query!(
        "DELETE FROM todos WHERE id = $1 AND user_id = $2",
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

// Swap positions with the todo just above or below (among its siblings), in
// one transaction, and say whether it moved: at either end (or for a todo
// that's gone) it doesn't.
pub async fn swap_with_neighbour(
    pool: &Pool,
    owner: Owner,
    id: i64,
    direction: Direction,
) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let found = sqlx::query!(
        "SELECT position, parent_id FROM todos WHERE id = $1 AND user_id = $2",
        id,
        owner.id()
    )
    .fetch_optional(&mut *tx)
    .await?;
    let Some(found) = found else {
        return Ok(false);
    };
    // Among its siblings: the list's todos, or one parent's sub-tasks.
    let neighbour = match direction {
        Direction::Up => sqlx::query!(
            "SELECT t.id, t.position FROM todos t
             WHERE t.position < $1 AND t.parent_id IS NOT DISTINCT FROM $2 AND t.user_id = $3
                 AND NOT is_history(t)
             ORDER BY t.position DESC, t.id DESC LIMIT 1",
            found.position,
            found.parent_id,
            owner.id()
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.id, row.position)),
        Direction::Down => sqlx::query!(
            "SELECT t.id, t.position FROM todos t
             WHERE t.position > $1 AND t.parent_id IS NOT DISTINCT FROM $2 AND t.user_id = $3
                 AND NOT is_history(t)
             ORDER BY t.position, t.id LIMIT 1",
            found.position,
            found.parent_id,
            owner.id()
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| (row.id, row.position)),
    };
    let Some((other, other_position)) = neighbour else {
        return Ok(false);
    };
    for (todo, to) in [(id, other_position), (other, found.position)] {
        sqlx::query!(
            "UPDATE todos SET position = $1 WHERE id = $2 AND user_id = $3",
            to,
            todo,
            owner.id()
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

// The todos due from `first` to `last` (inclusive), in due order, sub-tasks
// by their own date or their parent's. History shows (when it was due), but
// not its sub-tasks.
pub async fn due_between(
    pool: &Pool,
    owner: Owner,
    first: Date,
    last: Date,
) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE effective_due BETWEEN $2 AND $3 AND NOT under_history
         ORDER BY effective_due, list_path",
        owner.id(),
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
pub async fn suggestions(pool: &Pool, owner: Owner) -> Result<Vec<String>, Error> {
    sqlx::query_scalar!(
        "SELECT title FROM todos
         WHERE id IN (SELECT MAX(id) FROM todos WHERE user_id = $1 GROUP BY lower(title))
         ORDER BY id DESC LIMIT 100",
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// Everything that can be done at a place, in list order: todos at it, at a
// kind it is, and sub-tasks taking either from their todo (done ones too;
// the place's page sinks them).
pub async fn at_place(pool: &Pool, owner: Owner, place: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE (effective_place_id = $2
            OR effective_kind_id IN (SELECT kind_id FROM place_kinds WHERE place_id = $2))
         AND current
         ORDER BY list_path",
        owner.id(),
        place
    )
    .fetch_all(pool)
    .await
}

// An event's todos, current, in list order: those for it, and sub-tasks
// taking it from their todo (done ones too).
pub async fn for_event(pool: &Pool, owner: Owner, event: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE effective_event_id = $2 AND current
         ORDER BY list_path",
        owner.id(),
        event
    )
    .fetch_all(pool)
    .await
}

// A tag's todos, current, in list order: those with it, and sub-tasks of
// those (which have their todo's tags too).
pub async fn tagged(pool: &Pool, owner: Owner, tag: i64) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE EXISTS (SELECT 1 FROM todo_tags
                     WHERE todo_id = ANY(todo_rows.lineage) AND tag_id = $2)
         AND current
         ORDER BY list_path",
        owner.id(),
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
#[allow(clippy::too_many_arguments)]
pub async fn in_view(
    pool: &Pool,
    owner: Owner,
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
        "todo_rows($6) WHERE (NOT EXISTS (SELECT 1 FROM view_tags WHERE view_id = $1)
            OR EXISTS (SELECT 1 FROM todo_tags tt JOIN view_tags vt ON vt.tag_id = tt.tag_id
                       WHERE vt.view_id = $1 AND tt.todo_id = ANY(todo_rows.lineage)))
         AND ($2::date IS NULL OR (effective_due <= $2 AND (NOT done OR done_on = $3)))
         AND ($4 <> 'undated' OR effective_due IS NULL)
         AND ($5 <> 'hide' OR NOT done)
         AND current
         ORDER BY list_path",
        view,
        by,
        today,
        due,
        done,
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// Every todo, sub-tasks included, in list order.
pub async fn todos(pool: &Pool, owner: Owner) -> Result<Vec<Todo>, Error> {
    select_todos!(
        "todo_rows($1) WHERE current
         ORDER BY list_path",
        owner.id()
    )
    .fetch_all(pool)
    .await
}

// Moves a top-level todo to a stage before done ("todo" or "doing"),
// unticking it if it was done, in one write; false if it's gone, another
// account's, a sub-task (not a card) or history (which stays as it was).
pub async fn move_to_stage(pool: &Pool, owner: Owner, id: i64, stage: &str) -> Result<bool, Error> {
    let mut tx = pool.begin().await?;
    db::write_lock(&mut tx, owner).await?;
    let moved = sqlx::query!(
        "UPDATE todos AS t SET stage = $1, done = false, done_on = NULL
         WHERE t.id = $2 AND t.user_id = $3 AND t.parent_id IS NULL AND NOT is_history(t)",
        stage,
        id,
        owner.id()
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(moved.rows_affected() > 0)
}

// Whether this todo exists, is this account's, and isn't a repeating
// todo's history.
pub async fn is_current(pool: &Pool, owner: Owner, id: i64) -> Result<bool, Error> {
    let found = sqlx::query_scalar!(
        "SELECT t.id FROM todos t WHERE t.id = $1 AND t.user_id = $2 AND NOT is_history(t)",
        id,
        owner.id()
    )
    .fetch_optional(pool)
    .await?;
    Ok(found.is_some())
}
