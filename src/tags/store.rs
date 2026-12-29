// Tags in the database.
use sqlx::{SqliteConnection, SqlitePool};

// Give a todo these tags (as well as any it has), creating new ones (or
// reusing one by name, ignoring case).
pub async fn add(
    conn: &mut SqliteConnection,
    todo: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    for tag in tags {
        sqlx::query("INSERT INTO tags (name) VALUES (?) ON CONFLICT DO NOTHING")
            .bind(tag)
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "INSERT OR IGNORE INTO todo_tags (todo_id, tag_id)
             SELECT ?, id FROM tags WHERE name = ? COLLATE NOCASE",
        )
        .bind(todo)
        .bind(tag)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

// Make a todo's tags exactly these.
pub async fn set(
    conn: &mut SqliteConnection,
    todo: i64,
    tags: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM todo_tags WHERE todo_id = ?")
        .bind(todo)
        .execute(&mut *conn)
        .await?;
    add(conn, todo, tags).await
}

// A tag by name (ignoring case): its id and name as stored.
pub async fn find(pool: &SqlitePool, name: &str) -> Result<Option<(i64, String)>, sqlx::Error> {
    sqlx::query_as("SELECT id, name FROM tags WHERE name = ? COLLATE NOCASE")
        .bind(name)
        .fetch_optional(pool)
        .await
}
