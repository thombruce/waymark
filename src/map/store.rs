// The map's data: open todos at located places (`stops`).
use diesel::dsl::{case_when, exists, not};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use time::Date;

use crate::db::{Error, Pool};
use crate::schema::{kinds, place_kinds, places, todos};
use crate::todos::{
    column, effective, either_date, either_position, is_history, list_order, newer, parents,
    under_history,
};

// An open todo at a located place.
#[derive(Queryable)]
pub(super) struct Stop {
    pub(super) todo_id: i64,
    // A sub-task's labelled with its todo: "Milk (Pick up groceries)".
    pub(super) title: String,
    pub(super) due: Option<Date>,
    pub(super) place_id: i64,
    pub(super) place: String,
    pub(super) lat: f64,
    pub(super) lon: f64,
    // The kind of place it's here as ("supermarket"), when it's at a kind.
    pub(super) via: Option<String>,
}

// A stop as read: the todo's title and its parent's, apart.
type Row = (
    i64,
    String,
    Option<String>,
    Option<Date>,
    i64,
    String,
    f64,
    f64,
    Option<String>,
);

// ponytail: every open, placed todo, read whole into the page. Past a few
// hundred places, fetch by viewport and time instead (a JSON route; the
// plan's "Map at scale").
pub(super) async fn stops(pool: &Pool) -> Result<Vec<Stop>, Error> {
    let mut conn = pool.get().await?;
    let due = either_date(todos::due, parents.field(todos::due).nullable());
    // A sub-task at its own place or kind and date, else its parent's. At a
    // kind, it's at every place of that kind (one row each).
    let rows: Vec<Row> = todos::table
        .left_join(parents.on(parents.field(todos::id).nullable().eq(todos::parent_id)))
        .left_join(kinds::table.on(kinds::id.nullable().eq(effective!(kind_id))))
        .inner_join(
            places::table.on(places::id.nullable().eq(effective!(place_id)).or(exists(
                place_kinds::table
                    .filter(place_kinds::place_id.eq(places::id))
                    .filter(place_kinds::kind_id.nullable().eq(kinds::id.nullable())),
            ))),
        )
        .filter(not(todos::done))
        .filter(places::lat.is_not_null().and(places::lon.is_not_null()))
        // Not a sub-task left open under a repeating todo's history.
        .filter(not(under_history!()))
        .order(list_order!(places::name, places::id, due.is_null(), due))
        .select((
            todos::id,
            todos::title,
            parents.field(todos::title).nullable(),
            due,
            places::id,
            places::name,
            places::lat.assume_not_null(),
            places::lon.assume_not_null(),
            kinds::name.nullable(),
        ))
        .load(&mut conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(
            |(todo_id, title, parent, due, place_id, place, lat, lon, via)| Stop {
                todo_id,
                title: parent.map_or_else(|| title.clone(), |parent| format!("{title} ({parent})")),
                due,
                place_id,
                place,
                lat,
                lon,
                via,
            },
        )
        .collect())
}
