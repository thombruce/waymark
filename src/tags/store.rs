// Tags in the database, each account's its own.
use sqlx::PgConnection;

use crate::accounts::Owner;
use crate::db::{Error, Pool};

// Give a todo these tags (as well as any it has), creating new ones (or
// reusing one by name: names are citext, so ignoring case, per account). On
// the caller's transaction, under its write lock.
pub async fn add(
    conn: &mut PgConnection,
    owner: Owner,
    todo: i64,
    tags: &[String],
) -> Result<(), Error> {
    for tag in tags {
        sqlx::query!(
            "INSERT INTO tags (user_id, name) VALUES ($1, $2::text) ON CONFLICT DO NOTHING",
            owner.id(),
            tag
        )
        .execute(&mut *conn)
        .await?;
        sqlx::query!(
            "INSERT INTO todo_tags (user_id, todo_id, tag_id)
             SELECT $1, $2, id FROM tags WHERE user_id = $1 AND name = $3::text::citext
             ON CONFLICT DO NOTHING",
            owner.id(),
            todo,
            tag
        )
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

// Make a todo's tags exactly these.
pub async fn set(
    conn: &mut PgConnection,
    owner: Owner,
    todo: i64,
    tags: &[String],
) -> Result<(), Error> {
    sqlx::query!(
        "DELETE FROM todo_tags WHERE todo_id = $1 AND user_id = $2",
        todo,
        owner.id()
    )
    .execute(&mut *conn)
    .await?;
    add(conn, owner, todo, tags).await
}

// A tag by name (ignoring case): its id and name as stored. None, without
// asking, for a name no tag can have (from a URL, say: one with a NUL,
// which Postgres would refuse, or a space).
pub async fn find(pool: &Pool, owner: Owner, name: &str) -> Result<Option<(i64, String)>, Error> {
    if super::model::name(name) != Some(name) {
        return Ok(None);
    }
    let found = sqlx::query!(
        r#"SELECT id, name::text AS "name!" FROM tags WHERE user_id = $1 AND name = $2::text::citext"#,
        owner.id(),
        name
    )
    .fetch_optional(pool)
    .await?;
    Ok(found.map(|tag| (tag.id, tag.name)))
}
