// The map over SSH.
use crate::db::Pool;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};

use super::store::stops;
use crate::dates;

// The map over SSH: the places on it with all their open todos, by place
// (a screen holds no state to step through days with; the web does that).
pub async fn text(pool: Pool) -> Result<Text<'static>, crate::db::Error> {
    let today = dates::today();
    let stops = stops(&pool).await?;
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let mut lines = vec![
        Line::styled("Map", bold),
        Line::styled(
            "Open todos at places on the map.",
            Style::default().add_modifier(Modifier::DIM),
        ),
    ];
    if stops.is_empty() {
        lines.push(Line::default());
        lines.push(Line::from("No open todos at places on the map."));
    }
    let mut place = None;
    for stop in &stops {
        if place != Some(stop.place_id) {
            place = Some(stop.place_id);
            lines.push(Line::default());
            lines.push(Line::styled(stop.place.clone(), bold));
        }
        let when = match stop.due {
            Some(due) if due < today => format!("{}, overdue", dates::label(due, today)),
            Some(due) => dates::label(due, today),
            None => "any time".to_owned(),
        };
        let via = stop
            .via
            .as_ref()
            .map_or_else(String::new, |kind| format!(" · any {kind}"));
        lines.push(Line::from(format!(
            "  #{} ☐ {} · {when}{via}",
            stop.todo_id, stop.title
        )));
    }
    Ok(Text::from(lines))
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    #[tokio::test]
    async fn the_terminal_lists_places_with_their_open_todos() -> crate::testing::TestResult {
        let pool = crate::testing::database().await?;
        crate::testing::exec(&pool, "INSERT INTO places (name, lat, lon) VALUES ('Tesco', 54.3, -2.7), ('Nowhere', NULL, NULL)").await?;
        crate::todos::insert(&pool, "Milk", None).await?;
        crate::todos::insert(&pool, "Bread", None).await?;
        crate::todos::insert(&pool, "Lost", None).await?;
        crate::testing::exec(
            &pool,
            "UPDATE todos SET place_id = CASE id WHEN 3 THEN 2 ELSE 1 END",
        )
        .await?;
        crate::testing::exec(&pool, "UPDATE todos SET done = true WHERE id = 2").await?;
        let text = crate::map::ssh::text(pool).await?;
        let lines: Vec<String> = text.lines.iter().map(ToString::to_string).collect();
        assert_eq!(
            lines,
            [
                "Map",
                "Open todos at places on the map.",
                "",
                "Tesco",
                "  #1 ☐ Milk · any time"
            ]
        );
        Ok(())
    }
}
