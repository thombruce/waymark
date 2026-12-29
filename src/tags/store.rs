// Tags in the database.
use diesel::prelude::*;
use diesel_async::RunQueryDsl;

use crate::db::{Conn, Error, Pool};
use crate::schema::{tags, todo_tags};

// Give a todo these tags (as well as any it has), creating new ones (or
// reusing one by name: names are citext, so ignoring case). On the
// caller's transaction.
pub async fn add(conn: &mut Conn, todo: i64, names: &[String]) -> QueryResult<()> {
    for name in names {
        // On a clash, a no-op update (keeping the stored spelling), so
        // RETURNING gives the existing id.
        let tag: i64 = diesel::insert_into(tags::table)
            .values(tags::name.eq(name))
            .on_conflict(tags::name)
            .do_update()
            .set(tags::name.eq(tags::name))
            .returning(tags::id)
            .get_result(conn)
            .await?;
        diesel::insert_into(todo_tags::table)
            .values((todo_tags::todo_id.eq(todo), todo_tags::tag_id.eq(tag)))
            .on_conflict_do_nothing()
            .execute(conn)
            .await?;
    }
    Ok(())
}

// Make a todo's tags exactly these.
pub async fn set(conn: &mut Conn, todo: i64, names: &[String]) -> QueryResult<()> {
    diesel::delete(todo_tags::table.filter(todo_tags::todo_id.eq(todo)))
        .execute(conn)
        .await?;
    add(conn, todo, names).await
}

// A tag by name (ignoring case): its id and name as stored.
pub async fn find(pool: &Pool, name: &str) -> Result<Option<(i64, String)>, Error> {
    let mut conn = pool.get().await?;
    Ok(tags::table
        .filter(tags::name.eq(name))
        .select((tags::id, tags::name))
        .first(&mut conn)
        .await
        .optional()?)
}
