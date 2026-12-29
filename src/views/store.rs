// Saved views in the database.
use diesel::prelude::*;
use diesel_async::{AsyncConnection, RunQueryDsl};
use time::Date;

use super::model::{Checked, View};
use crate::dates;
use crate::db::{Conn, Error, Pool};
use crate::schema::{tags, view_tags, views};
use crate::todos;

const VIEW: (views::id, views::name, views::due, views::done) =
    (views::id, views::name, views::due, views::done);

pub(super) async fn find(pool: &Pool, id: i64) -> Result<Option<View>, Error> {
    let mut conn = pool.get().await?;
    Ok(views::table
        .find(id)
        .select(VIEW)
        .first(&mut conn)
        .await
        .optional()?)
}

// A view's tags' names, by name.
pub(super) async fn tag_names(pool: &Pool, view: i64) -> Result<Vec<String>, Error> {
    let mut conn = pool.get().await?;
    Ok(view_tags::table
        .inner_join(tags::table)
        .filter(view_tags::view_id.eq(view))
        .order(tags::name)
        .select(tags::name)
        .load(&mut conn)
        .await?)
}

// ponytail: nothing deletes tags yet. When something does, it must deal
// with views using them first (refuse, or say so): `view_tags` cascades, so
// a view whose tags all go would quietly show everything.
// A view's tags, made exactly these.
async fn set_tags(conn: &mut Conn, view: i64, tags: &[i64]) -> QueryResult<()> {
    diesel::delete(view_tags::table.filter(view_tags::view_id.eq(view)))
        .execute(conn)
        .await?;
    let rows: Vec<_> = tags
        .iter()
        .map(|tag| (view_tags::view_id.eq(view), view_tags::tag_id.eq(tag)))
        .collect();
    diesel::insert_into(view_tags::table)
        .values(rows)
        .on_conflict_do_nothing()
        .execute(conn)
        .await?;
    Ok(())
}

// The view's todos, as its filter says, today.
pub(super) async fn todos_of(pool: &Pool, view: &View) -> Result<Vec<todos::Todo>, Error> {
    let today = dates::today();
    let week_end = Date::from_julian_day(today.to_julian_day().saturating_add(7)).unwrap_or(today);
    todos::in_view(pool, view.id, &view.due, &view.done, today, week_end).await
}

// Every view with its tags' names, by name.
pub(super) async fn all(pool: &Pool) -> Result<Vec<(View, Vec<String>)>, Error> {
    let views: Vec<View> = {
        let mut conn = pool.get().await?;
        views::table
            .order((views::name, views::id))
            .select(VIEW)
            .load(&mut conn)
            .await?
    };
    let mut listed = Vec::new();
    for view in views {
        let tags = tag_names(pool, view.id).await?;
        listed.push((view, tags));
    }
    Ok(listed)
}

// A new view and its tags, in one transaction; its id.
pub(super) async fn insert(pool: &Pool, checked: &Checked) -> Result<i64, Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let id: i64 = diesel::insert_into(views::table)
            .values((
                views::name.eq(&checked.name),
                views::due.eq(checked.due),
                views::done.eq(checked.done),
            ))
            .returning(views::id)
            .get_result(conn)
            .await?;
        set_tags(conn, id, &checked.tags).await?;
        Ok(id)
    })
    .await
}

// A view and its tags saved, in one transaction; false if it's gone.
pub(super) async fn update(pool: &Pool, id: i64, checked: &Checked) -> Result<bool, Error> {
    let mut conn = pool.get().await?;
    conn.transaction(async |conn| {
        crate::db::write_lock(conn).await?;
        let saved = diesel::update(views::table.find(id))
            .set((
                views::name.eq(&checked.name),
                views::due.eq(checked.due),
                views::done.eq(checked.done),
            ))
            .execute(conn)
            .await?;
        if saved == 0 {
            return Ok(false);
        }
        set_tags(conn, id, &checked.tags).await?;
        Ok(true)
    })
    .await
}

pub(super) async fn remove(pool: &Pool, id: i64) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    diesel::delete(views::table.find(id))
        .execute(&mut conn)
        .await?;
    Ok(())
}
