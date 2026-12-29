// The map's data: open todos at located places (`stops`).
use sqlx::SqlitePool;

use crate::todos::is_history;

// An open todo at a located place.
#[derive(sqlx::FromRow)]
pub(super) struct Stop {
    pub(super) todo_id: i64,
    pub(super) title: String,
    pub(super) due: Option<String>,
    pub(super) place_id: i64,
    pub(super) place: String,
    pub(super) lat: f64,
    pub(super) lon: f64,
    // The kind of place it's here as ("supermarket"), when it's at a kind.
    pub(super) via: Option<String>,
}

// ponytail: every open, placed todo, read whole into the page. Past a few
// hundred places, fetch by viewport and time instead (a JSON route; the
// plan's "Map at scale").
pub(super) async fn stops(pool: &SqlitePool) -> Result<Vec<Stop>, sqlx::Error> {
    sqlx::query_as(concat!(
        // A sub-task at its own place or kind and date, else its parent's,
        // and labelled with its parent: "Milk (Pick up groceries)". At a
        // kind, it's at every place of that kind (one row each).
        "SELECT t.id AS todo_id,
                CASE WHEN pt.title IS NULL THEN t.title ELSE t.title || ' (' || pt.title || ')' END
                    AS title,
                COALESCE(t.due, pt.due) AS due, p.id AS place_id, p.name AS place, p.lat, p.lon,
                k.name AS via
         FROM todos t LEFT JOIN todos pt ON pt.id = t.parent_id
             LEFT JOIN kinds k ON k.id = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL
                 THEN pt.kind_id ELSE t.kind_id END
             JOIN places p ON p.id = CASE WHEN t.place_id IS NULL AND t.kind_id IS NULL
                     THEN pt.place_id ELSE t.place_id END
                 OR p.id IN (SELECT place_id FROM place_kinds WHERE kind_id = k.id)
         WHERE NOT t.done AND p.lat IS NOT NULL AND p.lon IS NOT NULL
             -- Not a sub-task left open under a repeating todo's history.
             AND NOT (pt.id IS NOT NULL AND ",
        is_history!("pt"),
        ") ORDER BY p.name COLLATE NOCASE, p.id, COALESCE(t.due, pt.due) IS NULL,
             COALESCE(t.due, pt.due), COALESCE(pt.position, t.position),
             t.parent_id IS NOT NULL, t.position, t.id"
    ))
    .fetch_all(pool)
    .await
}
