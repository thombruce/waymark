// Todos in the database: every query and write (none in handlers). Reads
// start from `todo_rows!` (a todo with its place, kind, parent and the
// parent's place and kind joined) and compose filters onto it: `current!`
// keeps a repeating todo's history out, `effective!` is a sub-task's place
// or kind falling back to its parent's, `list_order!` is the list's order.
// Macros, not functions, because the joined query's type can't be named;
// each expansion is checked by the compiler like any Diesel query.
use std::collections::HashSet;

use diesel::dsl::{case_when, exists, max, not};
use diesel::prelude::*;
use diesel::sql_types::{BigInt, Date as SqlDate, Nullable, Text};
use diesel_async::{AsyncConnection, RunQueryDsl};
use time::Date;

use super::model::{Direction, Todo, Where};
use crate::dates;
use crate::db::{Conn, Error, Pool};
use crate::schema::{kinds, place_kinds, places, todo_tags, todos, view_tags};
use crate::todos::repeat::Repeat;

diesel::alias!(
    // A sub-task's todo, and its place and kind.
    todos as parents: Parents,
    places as parent_places: ParentPlaces,
    kinds as parent_kinds: ParentKinds,
    // Another todo, for subqueries on todos: a later copy in a series
    // (`is_history!`), a series' copies, the latest of each title.
    todos as newer: Newer,
);

define_sql_function! {
    #[sql_name = "coalesce"]
    fn either_date(x: Nullable<SqlDate>, y: Nullable<SqlDate>) -> Nullable<SqlDate>
}

define_sql_function! {
    #[sql_name = "coalesce"]
    fn either_position(x: Nullable<BigInt>, y: BigInt) -> BigInt
}

define_sql_function! {
    fn lower(x: Text) -> Text
}

// The todos with everything `Todo` reads, as `Todo`'s fields.
macro_rules! todo_rows {
    () => {
        todos::table
            .left_join(places::table)
            .left_join(kinds::table)
            .left_join(parents.on(parents.field(todos::id).nullable().eq(todos::parent_id)))
            .left_join(
                parent_places.on(parent_places
                    .field(places::id)
                    .nullable()
                    .eq(parents.field(todos::place_id))),
            )
            .left_join(
                parent_kinds.on(parent_kinds
                    .field(kinds::id)
                    .nullable()
                    .eq(parents.field(todos::kind_id))),
            )
            .select((
                todos::id,
                todos::title,
                todos::done,
                todos::due,
                todos::place_id,
                places::name.nullable(),
                todos::kind_id,
                kinds::name.nullable(),
                todos::parent_id,
                parents.field(todos::title).nullable(),
                either_date(todos::due, parents.field(todos::due).nullable()),
                effective!(place_id),
                parent_places.field(places::name).nullable(),
                parent_kinds.field(kinds::name).nullable(),
                todos::repeat_every,
                todos::repeat_unit,
                todos::repeat_from,
                todos::series_id,
                // ponytail: the one untyped fragment, its own tags as one
                // string; a second query by ids if this ever needs typing.
                diesel::dsl::sql::<Nullable<Text>>(
                    "(SELECT string_agg(g.name::text, ' ') FROM todo_tags tt
                      JOIN tags g ON g.id = tt.tag_id WHERE tt.todo_id = todos.id)",
                ),
            ))
    };
}

// A sub-task's place or kind (`$column`): its own if it has either, else its
// parent's. (Within `todo_rows!`.)
macro_rules! effective {
    ($column:ident) => {
        case_when(
            todos::place_id.is_null().and(todos::kind_id.is_null()),
            parents.field(todos::$column).nullable(),
        )
        .otherwise(todos::$column)
    };
}

// A todo's column (`own`) or its parent's (`parent`).
macro_rules! column {
    (own, $column:ident) => {
        todos::$column
    };
    (parent, $column:ident) => {
        parents.field(todos::$column)
    };
}

// Whether a todo (`own`) or its parent (`parent`) is a repeating todo's
// history: a done copy with a newer copy in its series (copies' ids grow).
// The one definition.
macro_rules! is_history {
    ($t:ident) => {
        column!($t, done)
            .and(column!($t, series_id).is_not_null())
            .and(exists(
                newer
                    .filter(newer.field(todos::series_id).eq(column!($t, series_id)))
                    .filter(newer.field(todos::id).gt(column!($t, id))),
            ))
    };
}

// Whether a todo is a sub-task of history (`is_history!(parent)` with the
// guard a left join needs: no parent, no history).
macro_rules! under_history {
    () => {
        parents
            .field(todos::id)
            .nullable()
            .is_not_null()
            .and(is_history!(parent))
    };
}

// What's current: not history, nor a sub-task of history. (Within
// `todo_rows!`.)
macro_rules! current {
    () => {
        not(is_history!(own)).and(not(under_history!()))
    };
}

// The list's order: each todo, then its sub-tasks. (Positions rank
// siblings, so a sub-task sorts by its parent's first, then its own.)
macro_rules! list_order {
    ($($first:expr),* $(,)?) => {
        (
            $($first,)*
            either_position(parents.field(todos::position).nullable(), todos::position),
            todos::parent_id.is_not_null(),
            todos::position,
            todos::id,
        )
    };
}

pub(crate) use {column, effective, is_history, list_order, under_history};

// Renumber one set of siblings (the list's todos, or one todo's
// sub-tasks): the ids given first, in that order, then any the page didn't
// know of (added elsewhere since), in their current order. Unknown and
// repeated ids, and ids from another set, are ignored.
pub(super) async fn set_order(pool: &Pool, parent: Option<i64>, ids: &[i64]) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let current: Vec<i64> = todos::table
            .filter(todos::parent_id.is_not_distinct_from(parent))
            .order((todos::position, todos::id))
            .select(todos::id)
            .load(conn)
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
            diesel::update(todos::table.find(id))
                .set(todos::position.eq(position))
                .execute(conn)
                .await?;
        }
        Ok(())
    })
    .await
}

// The list's writes, shared by the web handlers and the terminal.

// Add to the end of the list, due when given.
#[cfg(test)]
pub async fn insert(pool: &Pool, title: &str, due: Option<Date>) -> Result<i64, Error> {
    insert_tagged(pool, title, due, &[]).await
}

// The next position, past every todo's (positions only rank siblings, so
// any number past them all will do). Under the write lock, so two adds
// can't take the same one: a tie would stop ↑/↓, which compare positions.
async fn next_position(conn: &mut Conn) -> QueryResult<i64> {
    let last: Option<i64> = todos::table
        .select(max(todos::position))
        .get_result(conn)
        .await?;
    Ok(last.unwrap_or(0).saturating_add(1))
}

// Add to the end of the list with these tags, together.
pub async fn insert_tagged(
    pool: &Pool,
    title: &str,
    due: Option<Date>,
    tags: &[String],
) -> Result<i64, Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let position = next_position(conn).await?;
        let id: i64 = diesel::insert_into(todos::table)
            .values((
                todos::title.eq(title),
                todos::due.eq(due),
                todos::position.eq(position),
            ))
            .returning(todos::id)
            .get_result(conn)
            .await?;
        crate::tags::add(conn, id, tags).await?;
        Ok(id)
    })
    .await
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
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let found: Option<i64> = todos::table
            .find(parent)
            .filter(todos::parent_id.is_null())
            .select(todos::id)
            .first(conn)
            .await
            .optional()?;
        let Some(parent) = found else {
            return Ok(None);
        };
        let position = next_position(conn).await?;
        let id: i64 = diesel::insert_into(todos::table)
            .values((
                todos::title.eq(title),
                todos::parent_id.eq(parent),
                todos::position.eq(position),
            ))
            .returning(todos::id)
            .get_result(conn)
            .await?;
        crate::tags::add(conn, id, tags).await?;
        Ok(Some(id))
    })
    .await
}

// A todo's sub-tasks, in order.
pub async fn subtasks(pool: &Pool, parent: i64) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    Ok(todo_rows!()
        .filter(todos::parent_id.eq(parent))
        .order((todos::position, todos::id))
        .load(&mut conn)
        .await?)
}

// One todo, if it exists.
pub async fn find(pool: &Pool, id: i64) -> Result<Option<Todo>, Error> {
    let mut conn = pool.get().await?;
    Ok(todo_rows!()
        .filter(todos::id.eq(id))
        .first(&mut conn)
        .await
        .optional()?)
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
    let mut conn = pool.get().await?;
    // The todo and its tags together.
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let saved = diesel::update(todos::table.find(id))
            .set((
                todos::title.eq(title),
                todos::due.eq(due),
                todos::place_id.eq(place),
                todos::kind_id.eq(kind),
                todos::repeat_every.eq(repeat.map(|r| r.every)),
                todos::repeat_unit.eq(repeat.map(|r| r.unit.column())),
                todos::repeat_from.eq(repeat.map(|r| r.from.column())),
            ))
            .execute(conn)
            .await?;
        if saved == 0 {
            return Ok(false);
        }
        crate::tags::set(conn, id, tags).await?;
        Ok(true)
    })
    .await
}

// Just its due date (the terminal's `w`), so it can't undo a title edited
// meanwhile; false if it's gone.
pub async fn set_due(pool: &Pool, id: i64, due: Option<Date>) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    let saved = diesel::update(todos::table.find(id))
        .set(todos::due.eq(due))
        .execute(&mut conn)
        .await?;
    Ok(saved > 0)
}

// Ticked or not; None if it's gone. Ticking a repeating one makes its next
// copy, in the same transaction.
pub async fn set_done(pool: &Pool, id: i64, done: bool) -> Result<Option<Todo>, Error> {
    let today = dates::today();
    // Its connection back to the pool before `find` takes one.
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        // History stays done: unticking it would open a second copy.
        let target = todos::table
            .filter(todos::id.eq(id))
            .filter(not(is_history!(own)));
        if done {
            diesel::update(target)
                .set((
                    todos::done.eq(true),
                    todos::done_on.eq(either_date(todos::done_on, Some(today))),
                ))
                .execute(conn)
                .await?;
            roll(conn, id, today).await?;
        } else {
            diesel::update(target)
                .set((todos::done.eq(false), todos::done_on.eq(None::<Date>)))
                .execute(conn)
                .await?;
        }
        QueryResult::Ok(())
    })
    .await?;
    drop(conn);
    find(pool, id).await
}

// Done, or not done again; false if it's gone. (The terminal's `d`.)
pub async fn toggle_done(pool: &Pool, id: i64) -> Result<bool, Error> {
    let today = dates::today();
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        // History stays done (nothing to toggle).
        let was: Option<bool> = todos::table
            .filter(todos::id.eq(id))
            .filter(not(is_history!(own)))
            .select(todos::done)
            .first(conn)
            .await
            .optional()?;
        let Some(was) = was else {
            return Ok(false);
        };
        diesel::update(todos::table.find(id))
            .set((
                todos::done.eq(!was),
                todos::done_on.eq((!was).then_some(today)),
            ))
            .execute(conn)
            .await?;
        if !was {
            roll(conn, id, today).await?;
        }
        Ok(true)
    })
    .await
}

// What `roll` reads of the todo ticked.
#[derive(Queryable)]
struct Ticked {
    title: String,
    due: Option<Date>,
    place_id: Option<i64>,
    kind_id: Option<i64>,
    parent_id: Option<i64>,
    position: i64,
    repeat_every: Option<i64>,
    repeat_unit: Option<String>,
    repeat_from: Option<String>,
    series_id: Option<i64>,
}

// A repeating todo just ticked: its next copy (same title, place or kind,
// rule and series, at the next date), with its sub-tasks again, unticked.
// Not for a sub-task, nor if the series already has an open copy (a second
// tick of the same one).
async fn roll(conn: &mut Conn, id: i64, today: Date) -> QueryResult<()> {
    let ticked: Option<Ticked> = todos::table
        .find(id)
        .select((
            todos::title,
            todos::due,
            todos::place_id,
            todos::kind_id,
            todos::parent_id,
            todos::position,
            todos::repeat_every,
            todos::repeat_unit,
            todos::repeat_from,
            todos::series_id,
        ))
        .first(conn)
        .await
        .optional()?;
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
    let open: Option<i64> = todos::table
        .filter(todos::series_id.eq(series))
        .filter(todos::id.ne(id))
        .filter(not(todos::done))
        .select(todos::id)
        .first(conn)
        .await
        .optional()?;
    if open.is_some() {
        return Ok(());
    }
    // Months keep the series' day: its first copy's, else this one's.
    let first: Option<Option<Date>> = todos::table
        .find(series)
        .select(todos::due)
        .first(conn)
        .await
        .optional()?;
    let day = crate::todos::repeat::series_day(ticked.due, first.flatten(), today);
    let Some(next) = rule.next(ticked.due, day, today) else {
        return Ok(());
    };
    insert_copy(conn, id, &ticked, rule, series, next).await
}

// The ticked todo's next copy, due `next`: into its series, with its
// sub-tasks again (unticked, undated) and its tags.
async fn insert_copy(
    conn: &mut Conn,
    id: i64,
    ticked: &Ticked,
    rule: Repeat,
    series: i64,
    next: Date,
) -> QueryResult<()> {
    diesel::update(todos::table.find(id))
        .set(todos::series_id.eq(series))
        .execute(conn)
        .await?;
    let copy: i64 = diesel::insert_into(todos::table)
        .values((
            todos::title.eq(&ticked.title),
            todos::due.eq(next),
            todos::place_id.eq(ticked.place_id),
            todos::kind_id.eq(ticked.kind_id),
            todos::position.eq(ticked.position),
            todos::repeat_every.eq(rule.every),
            todos::repeat_unit.eq(rule.unit.column()),
            todos::repeat_from.eq(rule.from.column()),
            todos::series_id.eq(series),
        ))
        .returning(todos::id)
        .get_result(conn)
        .await?;
    diesel::insert_into(todos::table)
        .values(todos::table.filter(todos::parent_id.eq(id)).select((
            todos::title,
            todos::place_id,
            todos::kind_id,
            copy.into_sql::<BigInt>().nullable(),
            todos::position,
        )))
        .into_columns((
            todos::title,
            todos::place_id,
            todos::kind_id,
            todos::parent_id,
            todos::position,
        ))
        .execute(conn)
        .await?;
    // Its tags too (its sub-tasks', ponytail: not yet).
    diesel::insert_into(todo_tags::table)
        .values(
            todo_tags::table
                .filter(todo_tags::todo_id.eq(id))
                .select((copy.into_sql::<BigInt>(), todo_tags::tag_id)),
        )
        .into_columns((todo_tags::todo_id, todo_tags::tag_id))
        .execute(conn)
        .await?;
    Ok(())
}

// A repeating todo's open copy (its next, once it's ticked).
pub(super) async fn next_copy(pool: &Pool, id: i64) -> Result<Option<i64>, Error> {
    let mut conn = pool.get().await?;
    let series = newer
        .filter(newer.field(todos::id).eq(id))
        .select(newer.field(todos::series_id));
    Ok(todos::table
        .filter(todos::series_id.nullable().eq_any(series))
        .filter(not(todos::done))
        .order(todos::id.desc())
        .select(todos::id)
        .first(&mut conn)
        .await
        .optional()?)
}

// A series' done copies, the latest first: when each was done (or due).
pub async fn history(pool: &Pool, series: i64) -> Result<Vec<Option<Date>>, Error> {
    let mut conn = pool.get().await?;
    Ok(todos::table
        .filter(todos::series_id.eq(series).or(todos::id.eq(series)))
        .filter(todos::done)
        .order(todos::id.desc())
        .limit(12)
        .select(either_date(todos::done_on, todos::due))
        .load(&mut conn)
        .await?)
}

pub async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    diesel::delete(todos::table.find(id))
        .execute(&mut conn)
        .await?;
    Ok(())
}

// Swap positions with the todo just above or below (among its siblings), in
// one transaction, and say whether it moved: at either end (or for a todo
// that's gone) it doesn't.
pub async fn swap_with_neighbour(
    pool: &Pool,
    id: i64,
    direction: Direction,
) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let found: Option<(i64, Option<i64>)> = todos::table
            .find(id)
            .select((todos::position, todos::parent_id))
            .first(conn)
            .await
            .optional()?;
        let Some((position, parent)) = found else {
            return Ok(false);
        };
        // Among its siblings: the list's todos, or one parent's sub-tasks.
        let siblings = todos::table
            .filter(todos::parent_id.is_not_distinct_from(parent))
            .filter(not(is_history!(own)))
            .select((todos::id, todos::position));
        let neighbour: Option<(i64, i64)> = match direction {
            Direction::Up => {
                siblings
                    .filter(todos::position.lt(position))
                    .order((todos::position.desc(), todos::id.desc()))
                    .first(conn)
                    .await
            }
            Direction::Down => {
                siblings
                    .filter(todos::position.gt(position))
                    .order((todos::position, todos::id))
                    .first(conn)
                    .await
            }
        }
        .optional()?;
        let Some((other, other_position)) = neighbour else {
            return Ok(false);
        };
        for (todo, to) in [(id, other_position), (other, position)] {
            diesel::update(todos::table.find(todo))
                .set(todos::position.eq(to))
                .execute(conn)
                .await?;
        }
        Ok(true)
    })
    .await
}

// The todos due from `first` to `last` (inclusive), in due order, sub-tasks
// by their own date or their parent's.
pub async fn due_between(pool: &Pool, first: Date, last: Date) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    let due = either_date(todos::due, parents.field(todos::due).nullable());
    Ok(todo_rows!()
        .filter(due.between(first, last))
        // History shows (when it was due), but not its sub-tasks.
        .filter(not(under_history!()))
        .order(list_order!(due))
        .load(&mut conn)
        .await?)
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
    let mut conn = pool.get().await?;
    let latest = newer
        .group_by(lower(newer.field(todos::title)))
        .select(max(newer.field(todos::id)));
    Ok(todos::table
        .filter(todos::id.nullable().eq_any(latest))
        .order(todos::id.desc())
        .limit(100)
        .select(todos::title)
        .load(&mut conn)
        .await?)
}

// Everything that can be done at a place, in list order: todos at it, at a
// kind it is, and sub-tasks taking either from their todo (done ones too;
// the place's page sinks them).
pub async fn at_place(pool: &Pool, place: i64) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    let its_kinds = place_kinds::table
        .filter(place_kinds::place_id.eq(place))
        .select(place_kinds::kind_id.nullable());
    Ok(todo_rows!()
        .filter(
            effective!(place_id)
                .eq(place)
                .or(effective!(kind_id).eq_any(its_kinds)),
        )
        .filter(current!())
        .order(list_order!())
        .load(&mut conn)
        .await?)
}

// A tag's todos, current, in list order: those with it, and sub-tasks of
// those (which have their todo's tags too).
pub async fn tagged(pool: &Pool, tag: i64) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    let with_tag = todo_tags::table.filter(todo_tags::tag_id.eq(tag));
    Ok(todo_rows!()
        .filter(
            exists(with_tag.filter(todo_tags::todo_id.eq(todos::id))).or(exists(
                with_tag.filter(todo_tags::todo_id.nullable().eq(todos::parent_id)),
            )),
        )
        .filter(current!())
        .order(list_order!())
        .load(&mut conn)
        .await?)
}

// A saved view's todos, current, in list order: with any of its tags (or
// their todo's), or every todo if it has none; due as its filter says (by
// their own date or their todo's: today or before, by `week_end`, or
// undated); done ones too unless it hides them (and, by date, only those
// done today). Each filter is added only when the view has it.
pub async fn in_view(
    pool: &Pool,
    view: i64,
    due: &str,
    done: &str,
    today: Date,
    week_end: Date,
) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    let tags: Vec<i64> = view_tags::table
        .filter(view_tags::view_id.eq(view))
        .select(view_tags::tag_id)
        .load(&mut conn)
        .await?;
    let mut query = todo_rows!().filter(current!()).into_boxed();
    if !tags.is_empty() {
        let with_any = todo_tags::table.filter(todo_tags::tag_id.eq_any(tags));
        query = query.filter(
            exists(with_any.clone().filter(todo_tags::todo_id.eq(todos::id))).or(exists(
                with_any.filter(todo_tags::todo_id.nullable().eq(todos::parent_id)),
            )),
        );
    }
    let effective_due = either_date(todos::due, parents.field(todos::due).nullable());
    let by_date = match due {
        "soon" => Some(today),
        "week" => Some(week_end),
        _ => None,
    };
    if let Some(by) = by_date {
        // By date, done ones only if done today: today's progress, not
        // every dated todo ever ticked.
        query = query
            .filter(effective_due.le(by))
            .filter(not(todos::done).or(todos::done_on.eq(today)));
    } else if due == "undated" {
        query = query.filter(effective_due.is_null());
    }
    if done == "hide" {
        query = query.filter(not(todos::done));
    }
    Ok(query.order(list_order!()).load(&mut conn).await?)
}

// Every todo, sub-tasks included, in list order.
pub async fn todos(pool: &Pool) -> Result<Vec<Todo>, Error> {
    let mut conn = pool.get().await?;
    Ok(todo_rows!()
        .filter(current!())
        .order(list_order!())
        .load(&mut conn)
        .await?)
}

// Whether this todo exists and isn't a repeating todo's history.
pub async fn is_current(pool: &Pool, id: i64) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    let found: Option<i64> = todos::table
        .filter(todos::id.eq(id))
        .filter(not(is_history!(own)))
        .select(todos::id)
        .first(&mut conn)
        .await
        .optional()?;
    Ok(found.is_some())
}
