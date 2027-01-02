// The map over SSH.
use crate::db::Pool;
use sherwood::ScreenContext;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};

use crate::dates;

// The map over SSH: the places on it with their open todos started, by
// place (a screen holds no state to step through days with; the web does
// that), and how many wait to start.
pub async fn text(ctx: ScreenContext<Pool>) -> Result<Text<'static>, crate::db::Error> {
    let pool = ctx.state.clone();
    let Some(owner) = crate::accounts::ssh_owner(&ctx) else {
        return Ok(Text::from(crate::accounts::SSH_SIGN_IN));
    };
    let today = dates::today();
    // Open, and started (the web's map goes by the day shown); the rest
    // counted, once each.
    let (stops, later): (Vec<_>, Vec<_>) = crate::todos::at_located_places(&pool, owner)
        .await?
        .into_iter()
        .partition(|stop| stop.starts.is_none_or(|starts| starts <= today));
    let waiting: std::collections::HashSet<i64> = later.iter().map(|stop| stop.todo_id).collect();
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
        lines.push(Line::from(if waiting.is_empty() {
            "No open todos at places on the map."
        } else {
            "No open todos at places on the map now."
        }));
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
        let via = crate::todos::where_label(&[], &stop.via)
            .map_or_else(String::new, |kinds| format!(" · {kinds}"));
        lines.push(Line::from(format!(
            "  #{} ☐ {} · {when}{via}",
            stop.todo_id, stop.title
        )));
    }
    if !waiting.is_empty() {
        lines.push(Line::default());
        lines.push(Line::styled(
            format!("{} not yet started", waiting.len()),
            Style::default().add_modifier(Modifier::DIM),
        ));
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
        crate::testing::exec(&pool, "INSERT INTO places (user_id, name, lat, lon) VALUES (1, 'Tesco', 54.3, -2.7), (1, 'Nowhere', NULL, NULL)").await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Milk", None).await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Bread", None).await?;
        crate::todos::insert(&pool, crate::testing::ADA, "Lost", None).await?;
        crate::testing::exec(
            &pool,
            "INSERT INTO todo_places (user_id, todo_id, place_id) VALUES (1, 1, 1), (1, 2, 1), (1, 3, 2)",
        )
        .await?;
        crate::testing::exec(&pool, "UPDATE todos SET done = true WHERE id = 2").await?;
        let text = crate::map::ssh::text(crate::testing::ssh(&pool, Some("ada")).await?).await?;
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
