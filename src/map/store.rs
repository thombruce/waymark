// The map's data: open todos at located places (`stops`).
use time::Date;

use crate::accounts::Owner;
use crate::db::{Error, Pool};

// An open todo at a located place.
pub(super) struct Stop {
    pub(super) todo_id: i64,
    // A sub-task's labelled with its todo: "Milk (Pick up groceries)".
    pub(super) title: String,
    pub(super) due: Option<Date>,
    pub(super) place_id: i64,
    pub(super) place: String,
    pub(super) lat: f64,
    pub(super) lon: f64,
    // The kinds of place it's here as ("supermarket"), when it's here by
    // kind and not by the place itself.
    pub(super) via: Vec<String>,
}

// ponytail: every open, placed todo, read whole into the page. Past a few
// hundred places, fetch by viewport and time instead (a JSON route; the
// plan's "Map at scale").
pub(super) async fn stops(pool: &Pool, owner: Owner) -> Result<Vec<Stop>, Error> {
    // A sub-task at its own places and kinds and date, else its parent's.
    // At each of its places and every place of each of its kinds, once a
    // place (one row each).
    sqlx::query_as!(
        Stop,
        r#"SELECT t.id AS "todo_id!",
                  CASE WHEN t.parent IS NULL THEN t.title ELSE t.title || ' (' || t.parent || ')' END
                      AS "title!",
                  t.effective_due AS "due?", p.id AS "place_id!", p.name::text AS "place!",
                  p.lat AS "lat!", p.lon AS "lon!",
                  CASE WHEN p.id = ANY(t.effective_place_ids) THEN '{}'::text[] ELSE
                      ARRAY(SELECT k.name::text
                            FROM kinds k JOIN place_kinds pk ON pk.kind_id = k.id
                            WHERE pk.place_id = p.id AND k.id = ANY(t.effective_kind_ids)
                            ORDER BY k.name)
                  END AS "via!"
           FROM todo_rows($1) t
               JOIN places p ON p.user_id = t.user_id AND (p.id = ANY(t.effective_place_ids)
                   OR p.id IN (SELECT place_id FROM place_kinds WHERE kind_id = ANY(t.effective_kind_ids)))
           WHERE t.user_id = $1 AND NOT t.done AND p.lat IS NOT NULL AND p.lon IS NOT NULL
               -- Not a sub-task left open under a repeating todo's history.
               AND NOT t.under_history
           ORDER BY p.name, p.id, t.effective_due IS NULL, t.effective_due,
               t.list_path"#,
        owner.id()
    )
    .fetch_all(pool)
    .await
}
