// The todo list over SSH: Sherwood's default terminal layout shows it as a
// route screen (`Site::screen`), and its actions (`Site::action`) are the
// list's writes, a key each. Todos are picked by their number on the screen.
use sherwood::Outcome;
use sherwood::ratatui::style::{Modifier, Style};
use sherwood::ratatui::text::{Line, Text};
use sqlx::SqlitePool;

use crate::todos::{self, Direction};

// The screen: each todo numbered, ticked off ones crossed out.
pub async fn text(pool: SqlitePool) -> Result<Text<'static>, sqlx::Error> {
    let todos = todos::todos(&pool).await?;
    let dim = Style::default().add_modifier(Modifier::DIM);
    let mut lines = vec![
        Line::styled("Todos", Style::default().add_modifier(Modifier::BOLD)),
        Line::styled("Pick a todo by its number.", dim),
        Line::default(),
    ];
    if todos.is_empty() {
        lines.push(Line::from("Nothing to do."));
    }
    for (number, todo) in (1_usize..).zip(todos) {
        let line = format!(
            "{number:>2}. {} {}",
            if todo.done { "☑" } else { "☐" },
            todo.title
        );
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
        Ok(title) => todos::insert(&pool, title).await.map(|()| Outcome::Done),
        Err(problem) => Ok(Outcome::Rejected(problem.to_owned())),
    }
}

// `d`: tick off (or un-tick) the todo with that number.
pub async fn done(pool: SqlitePool, input: String) -> Result<Outcome, sqlx::Error> {
    match pick(&pool, &input).await? {
        Ok(id) => todos::toggle_done(&pool, id).await.map(|_| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `x`: delete the todo with that number.
pub async fn delete(pool: SqlitePool, input: String) -> Result<Outcome, sqlx::Error> {
    match pick(&pool, &input).await? {
        Ok(id) => todos::remove(&pool, id).await.map(|()| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// `k` and `j`: move the todo with that number up or down one.
pub async fn move_by(
    pool: SqlitePool,
    input: String,
    direction: Direction,
) -> Result<Outcome, sqlx::Error> {
    match pick(&pool, &input).await? {
        Ok(id) => todos::swap_with_neighbour(&pool, id, direction)
            .await
            .map(|()| Outcome::Done),
        Err(rejected) => Ok(rejected),
    }
}

// The id of the todo numbered `input` on the screen (1 is the first), or
// the refusal to show. Numbers follow the list's current order.
async fn pick(pool: &SqlitePool, input: &str) -> Result<Result<i64, Outcome>, sqlx::Error> {
    let Ok(number) = input.trim().parse::<usize>() else {
        return Ok(Err(Outcome::Rejected("Type a todo's number.".to_owned())));
    };
    let todos = todos::todos(pool).await?;
    Ok(number
        .checked_sub(1)
        .and_then(|index| todos.get(index))
        .map(|todo| todo.id)
        .ok_or_else(|| Outcome::Rejected(format!("There's no todo {number}."))))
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
    async fn the_terminal_lists_and_edits_by_number() -> TestResult {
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
            [" 1. ☐ Milk", " 2. ☐ Eggs", " 3. ☐ Bread"]
        );

        assert!(matches!(
            done(pool.clone(), " 2 ".to_owned()).await?,
            Outcome::Done
        ));
        let text = text(pool.clone()).await?;
        let eggs = text.lines.get(4).ok_or("no line for Eggs")?;
        assert_eq!(eggs.to_string(), " 2. ☑ Eggs");
        assert!(eggs.style.add_modifier.contains(Modifier::CROSSED_OUT));

        move_by(pool.clone(), "3".to_owned(), Direction::Up).await?;
        move_by(pool.clone(), "1".to_owned(), Direction::Down).await?;
        assert_eq!(
            lines(&pool).await?,
            [" 1. ☐ Bread", " 2. ☐ Milk", " 3. ☑ Eggs"]
        );

        assert!(matches!(
            delete(pool.clone(), "1".to_owned()).await?,
            Outcome::Done
        ));
        assert_eq!(lines(&pool).await?, [" 1. ☐ Milk", " 2. ☑ Eggs"]);

        // Numbers that don't pick a todo are refused, with a reason.
        for (input, message) in [
            ("0", "There's no todo 0."),
            ("3", "There's no todo 3."),
            ("two", "Type a todo's number."),
        ] {
            let outcome = delete(pool.clone(), input.to_owned()).await?;
            assert_eq!(rejected(&outcome), Some(message), "{input}");
        }
        assert_eq!(lines(&pool).await?.len(), 2);
        Ok(())
    }
}
