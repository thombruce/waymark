// The map over SSH.
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use sqlx::SqlitePool;

use super::store::stops;
use crate::dates;

// The map over SSH: the places on it with all their open todos, by place
// (a screen holds no state to step through days with; the web does that).
pub async fn text(pool: SqlitePool) -> Result<Text<'static>, sqlx::Error> {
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
        let when = match stop.due.as_deref().and_then(dates::parse) {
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
