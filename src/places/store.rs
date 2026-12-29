// Places in the database.
use diesel::dsl::case_when;
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};

use super::model::Place;
use crate::db::{Error, Pool};
use crate::places::kinds;
use crate::schema::places;

const PLACE: (
    places::id,
    places::name,
    places::address,
    places::lat,
    places::lon,
) = (
    places::id,
    places::name,
    places::address,
    places::lat,
    places::lon,
);

// Every place, by name (citext: ignoring case).
pub async fn all(pool: &Pool) -> Result<Vec<Place>, Error> {
    let mut conn = pool.get().await?;
    Ok(places::table
        .order((places::name, places::id))
        .select(PLACE)
        .load(&mut conn)
        .await?)
}

pub async fn find(pool: &Pool, id: i64) -> Result<Option<Place>, Error> {
    let mut conn = pool.get().await?;
    Ok(places::table
        .find(id)
        .select(PLACE)
        .first(&mut conn)
        .await
        .optional()?)
}

// False if the place is gone.
pub(super) async fn set_point(
    pool: &Pool,
    id: i64,
    point: Option<(f64, f64)>,
) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    let saved = diesel::update(places::table.find(id))
        .set((
            places::lat.eq(point.map(|(lat, _)| lat)),
            places::lon.eq(point.map(|(_, lon)| lon)),
        ))
        .execute(&mut conn)
        .await?;
    Ok(saved > 0)
}

// A new place; its id.
pub(super) async fn insert(pool: &Pool, name: &str, address: Option<&str>) -> Result<i64, Error> {
    let mut conn = pool.get().await?;
    Ok(diesel::insert_into(places::table)
        .values((places::name.eq(name), places::address.eq(address)))
        .returning(places::id)
        .get_result(&mut conn)
        .await?)
}

// A place and its kinds saved together, or neither: whether it's still
// located (a new address forgets the old point; the right-hand sides read
// the row as it was), or None if it's gone.
pub(super) async fn update(
    pool: &Pool,
    id: i64,
    name: &str,
    address: Option<&str>,
    kinds: &[i64],
    new_kind: Option<&str>,
) -> Result<Option<bool>, Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let same_address = places::address.is_not_distinct_from(address);
        let lat: Option<Option<f64>> = diesel::update(places::table.find(id))
            .set((
                places::name.eq(name),
                places::address.eq(address),
                places::lat.eq(case_when(same_address, places::lat)),
                places::lon.eq(case_when(same_address, places::lon)),
            ))
            .returning(places::lat)
            .get_result(conn)
            .await
            .optional()?;
        let Some(lat) = lat else {
            return Ok(None);
        };
        kinds::set_for_place(conn, id, kinds, new_kind).await?;
        Ok(Some(lat.is_some()))
    })
    .await
}

// Its todos stay, placeless (ON DELETE SET NULL).
pub(super) async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    diesel::delete(places::table.find(id))
        .execute(&mut conn)
        .await?;
    Ok(())
}
