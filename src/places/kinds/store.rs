// Kinds in the database, and places' links to them.
use diesel::prelude::*;
use diesel_async::RunQueryDsl;

use super::model::Kind;
use crate::db::{Conn, Error, Pool};
use crate::schema::{kinds, place_kinds, places};

// Every kind, by name (citext: ignoring case).
pub async fn all(pool: &Pool) -> Result<Vec<Kind>, Error> {
    let mut conn = pool.get().await?;
    Ok(kinds::table
        .order((kinds::name, kinds::id))
        .select((kinds::id, kinds::name))
        .load(&mut conn)
        .await?)
}

// The names of the kinds a place is.
pub async fn names_of(pool: &Pool, place: i64) -> Result<Vec<String>, Error> {
    let mut conn = pool.get().await?;
    Ok(kinds::table
        .inner_join(place_kinds::table)
        .filter(place_kinds::place_id.eq(place))
        .order(kinds::name)
        .select(kinds::name)
        .load(&mut conn)
        .await?)
}

// The kinds a place is.
pub async fn of_place(pool: &Pool, place: i64) -> Result<Vec<i64>, Error> {
    let mut conn = pool.get().await?;
    Ok(place_kinds::table
        .filter(place_kinds::place_id.eq(place))
        .select(place_kinds::kind_id)
        .load(&mut conn)
        .await?)
}

// Each kind with the names of the places that are it (none, for a kind no
// place is yet).
pub async fn with_places(pool: &Pool) -> Result<Vec<(Kind, Vec<String>)>, Error> {
    let kinds = all(pool).await?;
    let mut conn = pool.get().await?;
    let links: Vec<(i64, String)> = place_kinds::table
        .inner_join(places::table)
        .order(places::name)
        .select((place_kinds::kind_id, places::name))
        .load(&mut conn)
        .await?;
    Ok(kinds
        .into_iter()
        .map(|kind| {
            let places = links
                .iter()
                .filter(|(id, _)| *id == kind.id)
                .map(|(_, name)| name.clone())
                .collect();
            (kind, places)
        })
        .collect())
}

// Make a place exactly these kinds (unknown ids ignored), plus a new one by
// name, created unless a kind already has that name (ignoring case). On the
// caller's transaction, so it saves with the rest of the place or not at all.
pub async fn set_for_place(
    conn: &mut Conn,
    place: i64,
    ids: &[i64],
    new: Option<&str>,
) -> QueryResult<()> {
    diesel::delete(place_kinds::table.filter(place_kinds::place_id.eq(place)))
        .execute(conn)
        .await?;
    let known = kinds::table
        .filter(kinds::id.eq_any(ids))
        .select((place.into_sql::<diesel::sql_types::BigInt>(), kinds::id));
    diesel::insert_into(place_kinds::table)
        .values(known)
        .into_columns((place_kinds::place_id, place_kinds::kind_id))
        .on_conflict_do_nothing()
        .execute(conn)
        .await?;
    if let Some(name) = new {
        // On a clash, a no-op update (keeping the stored spelling), so
        // RETURNING gives the existing id.
        let kind: i64 = diesel::insert_into(kinds::table)
            .values(kinds::name.eq(name))
            .on_conflict(kinds::name)
            .do_update()
            .set(kinds::name.eq(kinds::name))
            .returning(kinds::id)
            .get_result(conn)
            .await?;
        diesel::insert_into(place_kinds::table)
            .values((
                place_kinds::place_id.eq(place),
                place_kinds::kind_id.eq(kind),
            ))
            .on_conflict_do_nothing()
            .execute(conn)
            .await?;
    }
    Ok(())
}

pub(super) async fn find(pool: &Pool, id: i64) -> Result<Option<String>, Error> {
    let mut conn = pool.get().await?;
    Ok(kinds::table
        .find(id)
        .select(kinds::name)
        .first(&mut conn)
        .await
        .optional()?)
}

// False if it's gone.
pub(super) async fn rename(pool: &Pool, id: i64, name: &str) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    let saved = diesel::update(kinds::table.find(id))
        .set(kinds::name.eq(name))
        .execute(&mut conn)
        .await?;
    Ok(saved > 0)
}

// Places stop being it; its todos stay, without a kind (ON DELETE CASCADE
// and SET NULL).
pub(super) async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    diesel::delete(kinds::table.find(id))
        .execute(&mut conn)
        .await?;
    Ok(())
}
