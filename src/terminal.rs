// The todo list over SSH: Sherwood's default terminal layout shows it as a
// route screen (`Site::screen`), and its actions (`Site::action`) are the
// list's writes, a key each. Todos are picked by their id (`#17`), not their
// place in the list: the screen can be stale (it reloads on `r` or after an
// action), and a place would then pick a different todo than the one seen.
use sherwood::Outcome;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use sqlx::SqlitePool;

use crate::dates;
use crate::todos::{self, Direction};

// The screen: each todo with its id, ticked off ones crossed out.
pub async fn text(pool: SqlitePool) -> Result<Text<'static>, sqlx::Error> {
    let todos = todos::todos(&pool).await?;
    let dim = Style::default().add_modifier(Modifier::DIM);
    let mut lines = vec![
        Line::styled("Todos", Style::default().add_modifier(Modifier::BOLD)),
        Line::styled("Pick a todo by its #number.", dim),
        Line::default(),
    ];
    if todos.is_empty() {
        lines.push(Line::from("Nothing to do."));
    }
    let today = dates::today();
    for todo in todos {
        let mark = if todo.done { "☑" } else { "☐" };
        let mut line = format!("#{} {mark} {}", todo.id, todo.title);
        // When it's due, as on the web: "· 30 Dec", ", overdue" if not done.
        if let Some(due) = todo.due.as_deref().and_then(dates::parse) {
            line.push_str(" · ");
            line.push_str(&dates::label(due, today));
            if !todo.done && due < today {
                line.push_str(", overdue");
            }
        }
        lines.push(if todo.done {
            Line::styled(line, dim.add_modifier(Modifier::CROSSED_OUT))
        } else {
            Line::from(line)
        });
    }
    Ok(Text::from(lines))
}

// `a`: the input is the new todo's title.
pub async fn add(pool: SqlitePool, input: String) -> Result<Outcome, sqlx::Error> {
    match todos::validate(&input) {
        Ok(title) => todos::insert(&pool, &title, None)
            .await
            .map(|()| Outcome::Done),
        Err(problem) => Ok(Outcome::Rejected(problem.to_owned())),
    }
}

// `d`: tick off (or un-tick) the todo with that id.
pub async fn done(pool: SqlitePool, input: String) -> Result<Outcome, sqlx::Error> {
    match pick(&pool, &input).await? {
        Ok(id) => todos::toggle_done(&pool, id).await.map(|_| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `x`: delete the todo with that id.
pub async fn delete(pool: SqlitePool, input: String) -> Result<Outcome, sqlx::Error> {
    match pick(&pool, &input).await? {
        Ok(id) => todos::remove(&pool, id).await.map(|()| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `k` and `j`: move the todo with that id up or down one. At either end
// that's refused rather than silently doing nothing.
pub async fn move_by(
    pool: SqlitePool,
    input: String,
    direction: Direction,
) -> Result<Outcome, sqlx::Error> {
    let id = match pick(&pool, &input).await? {
        Ok(id) => id,
        Err(rejected) => return Ok(rejected),
    };
    if todos::swap_with_neighbour(&pool, id, direction).await? {
        return Ok(Outcome::Done);
    }
    let message = match direction {
        Direction::Up => "It's already at the top.",
        Direction::Down => "It's already at the bottom.",
    };
    Ok(Outcome::Rejected(message.to_owned()))
}

// The id typed (`17` or `#17`), if that todo exists; else the refusal to
// show, with the prompt left open.
async fn pick(pool: &SqlitePool, input: &str) -> Result<Result<i64, Outcome>, sqlx::Error> {
    let input = input.trim();
    let Ok(id) = input
        .strip_prefix('#')
        .unwrap_or(input)
        .trim()
        .parse::<i64>()
    else {
        return Ok(Err(Outcome::Rejected("Type a todo's #number.".to_owned())));
    };
    let exists: Option<i64> = sqlx::query_scalar("SELECT id FROM todos WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(exists.ok_or_else(|| Outcome::Rejected(format!("There's no todo #{id}."))))
}

// Tests are allowed to panic (asserts); the panic-restriction lints target the
// long-running server, not the test harness.
#[cfg(test)]
#[allow(clippy::panic_in_result_fn)]
mod tests {
    use super::{add, delete, done, move_by, text};
    use crate::todos::Direction;
    use sherwood::Outcome;
    use sherwood::ratatui::style::Modifier;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    async fn lines(pool: &sqlx::SqlitePool) -> Result<Vec<String>, sqlx::Error> {
        let text = text(pool.clone()).await?;
        Ok(text.lines.iter().skip(3).map(ToString::to_string).collect())
    }

    fn rejected(outcome: &Outcome) -> Option<&str> {
        match outcome {
            Outcome::Rejected(message) => Some(message),
            Outcome::Done => None,
        }
    }

    #[tokio::test]
    async fn the_terminal_lists_and_edits_by_id() -> TestResult {
        let pool = crate::connect("sqlite::memory:").await?;
        assert_eq!(lines(&pool).await?, ["Nothing to do."]);

        for title in ["Milk", "Eggs", "Bread"] {
            assert!(matches!(
                add(pool.clone(), title.to_owned()).await?,
                Outcome::Done
            ));
        }
        let blank = add(pool.clone(), "  ".to_owned()).await?;
        assert_eq!(rejected(&blank), Some("Add a title."));
        assert_eq!(
            lines(&pool).await?,
            ["#1 ☐ Milk", "#2 ☐ Eggs", "#3 ☐ Bread"]
        );

        assert!(matches!(
            done(pool.clone(), " 2 ".to_owned()).await?,
            Outcome::Done
        ));
        let text = text(pool.clone()).await?;
        let eggs = text.lines.get(4).ok_or("no line for Eggs")?;
        assert_eq!(eggs.to_string(), "#2 ☑ Eggs");
        assert!(eggs.style.add_modifier.contains(Modifier::CROSSED_OUT));

        // Ids stay with their todos as they move.
        for (input, direction) in [("3", Direction::Up), ("#1", Direction::Down)] {
            let outcome = move_by(pool.clone(), input.to_owned(), direction).await?;
            assert!(matches!(outcome, Outcome::Done), "{input}");
        }
        assert_eq!(
            lines(&pool).await?,
            ["#3 ☐ Bread", "#1 ☐ Milk", "#2 ☑ Eggs"]
        );
        // Past either end is refused, not silently ignored.
        let top = move_by(pool.clone(), "3".to_owned(), Direction::Up).await?;
        assert_eq!(rejected(&top), Some("It's already at the top."));
        let bottom = move_by(pool.clone(), "2".to_owned(), Direction::Down).await?;
        assert_eq!(rejected(&bottom), Some("It's already at the bottom."));

        assert!(matches!(
            delete(pool.clone(), "#3".to_owned()).await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk", "#2 ☑ Eggs"]);

        // An id that's gone (a stale screen) is refused, never another todo.
        for (input, message) in [
            ("3", "There's no todo #3."),
            ("0", "There's no todo #0."),
            ("two", "Type a todo's #number."),
        ] {
            let outcome = delete(pool.clone(), input.to_owned()).await?;
            assert_eq!(rejected(&outcome), Some(message), "{input}");
        }
        assert_eq!(lines(&pool).await?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn an_id_is_never_reused() -> TestResult {
        let pool = crate::connect("sqlite::memory:").await?;
        for title in ["Milk", "Eggs"] {
            add(pool.clone(), title.to_owned()).await?;
        }
        // The newest todo goes; a new one mustn't take its id, or a screen
        // still showing #2 would act on it.
        delete(pool.clone(), "2".to_owned()).await?;
        add(pool.clone(), "Rent".to_owned()).await?;
        assert_eq!(lines(&pool).await?, ["#1 ☐ Milk", "#3 ☐ Rent"]);
        let stale = delete(pool.clone(), "2".to_owned()).await?;
        assert_eq!(rejected(&stale), Some("There's no todo #2."));
        assert_eq!(lines(&pool).await?.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn the_terminal_shows_due_dates() -> TestResult {
        let pool = crate::connect("sqlite::memory:").await?;
        let past = crate::dates::parse("2001-01-02").ok_or("date")?;
        crate::todos::insert(&pool, "Renew passport", Some(past)).await?;
        crate::todos::insert(&pool, "Milk", None).await?;
        assert_eq!(
            lines(&pool).await?,
            ["#1 ☐ Renew passport · 2 Jan 2001, overdue", "#2 ☐ Milk"]
        );
        done(pool.clone(), "1".to_owned()).await?;
        assert_eq!(
            lines(&pool).await?.first().map(String::as_str),
            Some("#1 ☑ Renew passport · 2 Jan 2001")
        );
        Ok(())
    }
}
